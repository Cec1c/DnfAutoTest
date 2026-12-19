//! Offline, bounded file checks. Never map a module or return runtime addresses.
mod pe;
pub use pe::{Arch, Image, Section};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Unique,
    Missing,
    Ambiguous,
    WrongArchitecture,
    MissingSection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RvaMatch {
    Unique(u32),
    Missing,
    Ambiguous,
    MissingSection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rules {
    arch: Arch,
    sections: Vec<String>,
    signatures: BTreeMap<String, String>,
}

pub struct Profile {
    arch: Arch,
    sections: Vec<String>,
    signatures: BTreeMap<String, Vec<Option<u8>>>,
}

pub fn parse_pattern(raw: &str) -> Result<Vec<Option<u8>>, &'static str> {
    let mut pattern = Vec::new();
    for token in raw.split_ascii_whitespace() {
        pattern.push(match token {
            "??" => None,
            s if s.len() == 2 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Some(u8::from_str_radix(s, 16).map_err(|_| "bad byte")?)
            }
            _ => return Err("invalid pattern"),
        });
    }
    if pattern.is_empty() || pattern.len() > 128 || !pattern.iter().any(Option::is_some) {
        return Err("invalid signature");
    }
    Ok(pattern)
}

fn matches_slice(slice: &[u8], pattern: &[Option<u8>]) -> bool {
    slice.len() == pattern.len()
        && pattern
            .iter()
            .zip(slice)
            .all(|(p, b)| p.is_none_or(|n| n == *b))
}

fn find_in_section(data: &[u8], pattern: &[Option<u8>], found: &mut Vec<usize>, limit: usize) {
    if pattern.is_empty() || data.len() < pattern.len() {
        return;
    }
    let Some((anchor_idx, anchor_byte)) = pattern
        .iter()
        .enumerate()
        .find_map(|(i, b)| b.map(|v| (i, v)))
    else {
        return;
    };
    let tail_len = pattern.len() - anchor_idx;
    let mut cursor = anchor_idx;
    let end = data.len() - tail_len + 1;
    while cursor < end {
        let Some(rel) = data[cursor..end].iter().position(|&b| b == anchor_byte) else {
            break;
        };
        let pos = cursor + rel - anchor_idx;
        if matches_slice(&data[pos..pos + pattern.len()], pattern) {
            found.push(pos);
            if found.len() >= limit {
                return;
            }
        }
        cursor = pos + anchor_idx + 1;
    }
}

pub fn match_at_rva(image: &Image<'_>, rva: u32, pattern: &[Option<u8>]) -> bool {
    !pattern.is_empty()
        && image
            .section_slice_at_rva(rva, pattern.len())
            .is_some_and(|slice| matches_slice(slice, pattern))
}

/// Scan all sections matching any declared name and return the unique RVA when unambiguous.
pub fn scan_rva(image: &Image<'_>, section_names: &[&str], pattern: &[Option<u8>]) -> RvaMatch {
    if pattern.is_empty() || !pattern.iter().any(Option::is_some) {
        return RvaMatch::Missing;
    }
    let selected: Vec<_> = image
        .sections()
        .iter()
        .copied()
        .filter(|sec| section_names.contains(&sec.name))
        .collect();
    if selected.is_empty() {
        return RvaMatch::MissingSection;
    }
    let mut hit_rva = None;
    for section in selected {
        let mut offsets = Vec::with_capacity(2);
        find_in_section(section.data, pattern, &mut offsets, 2);
        for offset in offsets {
            let Some(rva) = section.virtual_address.checked_add(offset as u32) else {
                return RvaMatch::Ambiguous;
            };
            if hit_rva.replace(rva).is_some() {
                return RvaMatch::Ambiguous;
            }
        }
    }
    hit_rva.map_or(RvaMatch::Missing, RvaMatch::Unique)
}

impl Profile {
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, &'static str> {
        use std::io::Read;
        let mut rules = String::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(65537).read_to_string(&mut rules))
            .map_err(|_| "unreadable profile")?;
        Self::parse(&rules)
    }

    /// Invalid input rejects the entire profile; no fallback to a default.
    pub fn parse(toml: &str) -> Result<Self, &'static str> {
        if toml.len() > 65536 {
            return Err("profile too large");
        }
        let rules: Rules = toml::from_str(toml).map_err(|_| "invalid profile")?;
        let mut sections = rules.sections;
        let count = sections.len();
        sections.sort_unstable();
        sections.dedup();
        if !(1..=16).contains(&count)
            || count != sections.len()
            || sections
                .iter()
                .any(|s| s.is_empty() || s.len() > 8 || !s.is_ascii())
            || !(1..=64).contains(&rules.signatures.len())
        {
            return Err("invalid profile bounds");
        }
        let mut signatures = BTreeMap::new();
        for (name, raw) in rules.signatures {
            if name.is_empty() || name.len() > 64 {
                return Err("invalid signature");
            }
            let pattern = parse_pattern(&raw)?;
            signatures.insert(name, pattern);
        }
        Ok(Self {
            arch: rules.arch,
            sections,
            signatures,
        })
    }

    /// Count matches across declared sections, including overlaps. Never join
    /// adjacent sections or treat raw alignment padding as part of the data.
    pub fn inspect(&self, image: &Image<'_>) -> BTreeMap<&str, Outcome> {
        let mut selected = Vec::new();
        let mut all_present = true;
        for name in &self.sections {
            let matches = image.sections_named(name);
            if matches.is_empty() {
                all_present = false;
                break;
            }
            selected.extend(matches);
        }
        self.signatures
            .iter()
            .map(|(name, pattern)| {
                let outcome = if image.arch != self.arch {
                    Outcome::WrongArchitecture
                } else if all_present {
                    let mut hits = Vec::with_capacity(2);
                    for section in &selected {
                        find_in_section(section.data, pattern, &mut hits, 2);
                        if hits.len() >= 2 {
                            break;
                        }
                    }
                    match hits.len() {
                        0 => Outcome::Missing,
                        1 => Outcome::Unique,
                        _ => Outcome::Ambiguous,
                    }
                } else {
                    Outcome::MissingSection
                };
                (name.as_str(), outcome)
            })
            .collect()
    }
}
