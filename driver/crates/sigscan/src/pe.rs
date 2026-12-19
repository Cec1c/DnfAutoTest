use serde::Deserialize;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    X86,
    X64,
}

#[derive(Clone, Copy, Debug)]
pub struct Section<'a> {
    pub name: &'a str,
    pub virtual_address: u32,
    pub data: &'a [u8],
}

pub struct Image<'a> {
    pub arch: Arch,
    pub dll: bool,
    pub image_base: u64,
    sections: Vec<Section<'a>>,
}

fn u16_at(data: &[u8], at: usize) -> usize {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap()) as usize
}

fn u32_at(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

impl<'a> Image<'a> {
    /// Strict file-layout subset for x86/x64 images, not a Windows loader.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let dos = data.get(..64)?;
        if !dos.starts_with(b"MZ") {
            return None;
        }
        let offset = u32_at(dos, 60);
        if offset < 64 {
            return None;
        }
        let pe = data.get(offset..)?;
        let header = pe.get(..24)?;
        if !header.starts_with(b"PE\0\0") || u16_at(header, 22) & 2 == 0 {
            return None;
        }
        let count = u16_at(header, 6);
        if !(1..=96).contains(&count) {
            return None;
        }
        let len = u16_at(header, 20);
        let opt = pe.get(24..24 + len)?;
        if len < 96 {
            return None;
        }
        let (arch, fixed, image_base) = match (u16_at(header, 4), u16_at(opt, 0)) {
            (0x14c, 0x10b) => (Arch::X86, 96, u32_at(opt, 28) as u64),
            (0x8664, 0x20b) if len >= 112 => (Arch::X64, 112, u64_at(opt, 24)),
            _ => return None,
        };
        if u32_at(opt, fixed - 4) > (len - fixed) / 8 {
            return None;
        }
        let table_end = 24 + len + count * 40;
        let table = pe.get(24 + len..table_end)?;
        let headers = u32_at(opt, 60);
        let image_size = u32_at(opt, 56);
        let section_align = u32_at(opt, 32);
        let file_align = u32_at(opt, 36);
        if headers < offset + table_end
            || headers > data.len()
            || image_size < headers
            || !section_align.is_power_of_two()
            || !file_align.is_power_of_two()
            || section_align < file_align
            || !headers.is_multiple_of(file_align)
            || !image_size.is_multiple_of(section_align)
        {
            return None;
        }

        let mut sections = Vec::with_capacity(count);
        let mut ranges = Vec::new();
        let mut next_va = headers;
        for row in table.chunks_exact(40) {
            let n = row[..8].iter().position(|&b| b == 0).unwrap_or(8);
            let name = std::str::from_utf8(&row[..n]).ok()?;
            // COFF long-name references do not belong in an executable image.
            if name.is_empty()
                || name.starts_with('/')
                || !name.bytes().all(|b| b.is_ascii_graphic())
                || row[n..8].iter().any(|&b| b != 0)
            {
                return None;
            }
            let vs = u32_at(row, 8);
            let va = u32_at(row, 12);
            let size = u32_at(row, 16);
            let start = u32_at(row, 20);
            if va < next_va || !va.is_multiple_of(section_align) {
                return None;
            }
            next_va = va.checked_add(vs.max(size))?;
            if next_va > image_size {
                return None;
            }
            let end = start.checked_add(size)?;
            if size != 0 {
                if start < headers
                    || !start.is_multiple_of(file_align)
                    || !size.is_multiple_of(file_align)
                    || ranges.iter().any(|&(a, b)| start < b && a < end)
                {
                    return None;
                }
                ranges.push((start, end));
            }
            let raw = data.get(start..end)?;
            let useful = if vs == 0 { size } else { size.min(vs) };
            sections.push(Section {
                name,
                virtual_address: u32::try_from(va).ok()?,
                data: &raw[..useful],
            });
        }
        Some(Self {
            arch,
            dll: u16_at(header, 22) & 0x2000 != 0,
            image_base,
            sections,
        })
    }

    pub fn sections(&self) -> &[Section<'a>] {
        &self.sections
    }

    pub fn sections_named<'b>(&'b self, name: &'b str) -> Vec<Section<'a>> {
        self.sections
            .iter()
            .copied()
            .filter(|section| section.name == name)
            .collect()
    }

    pub fn section_slice_at_rva(&self, rva: u32, len: usize) -> Option<&'a [u8]> {
        for section in &self.sections {
            if let Some(delta) = rva.checked_sub(section.virtual_address) {
                let start = delta as usize;
                let end = start.checked_add(len)?;
                if end <= section.data.len() {
                    return Some(&section.data[start..end]);
                }
            }
        }
        None
    }

    pub fn has_test_marker(&self) -> bool {
        self.sections.iter().any(|section| {
            let lower = section.name.to_ascii_lowercase();
            lower == ".autotes" || lower.contains("autotest")
        })
    }
}
