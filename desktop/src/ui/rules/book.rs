//! Compact, immutable rule storage that doubles as its own search index.
//!
//! A configuration can hold hundreds of thousands of rules. Rows therefore own no strings: the few
//! distinct type and target pairs are shared, and payloads are packed into exactly sized blocks.

use std::{array, borrow::Cow, collections::HashMap, iter};

use clash_verge_mihomo::{RuleRef, models::RuleType};
use memchr::memmem::Finder;

use crate::ui::search::Filter;

/// Rows per block. Fixed, so a row number leads to its block without a search.
const ROWS: usize = 4096;

struct Entry {
    /// End of this string, past its NUL.
    end: u32,
    tag: u32,
}

/// Tagged strings stored back to back, each closed by a NUL so that no literal query spans two.
struct Packed {
    text: Box<str>,
    entries: Box<[Entry]>,
}

impl Packed {
    fn get(&self, at: usize) -> &str {
        let start = at.checked_sub(1).map_or(0, |previous| self.entries[previous].end);
        &self.text[start as usize..self.entries[at].end as usize - 1]
    }

    /// Calls `found` once, in order, for each string that contains the needle.
    fn find(&self, needle: &Finder<'_>, mut found: impl FnMut(usize)) {
        let bytes = self.text.as_bytes();
        let (mut offset, mut at) = (0, 0);
        while let Some(hit) = needle.find(&bytes[offset..]).map(|hit| offset + hit) {
            if hit >= self.entries[at].end as usize {
                at += self.entries[at..].partition_point(|entry| entry.end as usize <= hit);
            }
            found(at);
            offset = self.entries[at].end as usize;
            at += 1;
        }
    }
}

#[derive(Default)]
struct Packer {
    text: String,
    entries: Vec<Entry>,
}

impl Packer {
    fn push(&mut self, value: &str, tag: u32) -> anyhow::Result<()> {
        self.text.push_str(value);
        self.text.push('\0');
        self.entries.push(Entry {
            end: u32::try_from(self.text.len())?,
            tag,
        });
        Ok(())
    }

    /// Copies the content into exact allocations and keeps the buffers for the next block.
    fn pack(&mut self) -> Packed {
        let packed = Packed {
            text: self.text.as_str().into(),
            entries: self.entries.drain(..).collect(),
        };
        self.text.clear();
        packed
    }
}

/// One bit per row of a block.
struct Hits([u64; ROWS / 64]);

impl Hits {
    const fn insert(&mut self, row: usize) {
        self.0[row / 64] |= 1 << (row % 64);
    }
    const fn remove(&mut self, row: usize) {
        self.0[row / 64] &= !(1 << (row % 64));
    }
    const fn contains(&self, row: usize) -> bool {
        self.0[row / 64] >> (row % 64) & 1 == 1
    }
    fn len(&self) -> usize {
        self.0.iter().map(|word| word.count_ones() as usize).sum()
    }

    fn rows(&self) -> impl Iterator<Item = u32> {
        (0..).step_by(64).zip(self.0).flat_map(|(first, mut word)| {
            iter::from_fn(move || {
                let bit = (word != 0).then(|| word.trailing_zeros())?;
                word &= word - 1;
                Some(first + bit)
            })
        })
    }
}

/// Up to [`ROWS`] consecutive rules.
struct Block {
    /// Lowercase payloads of every row, tagged with their route.
    folded: Packed,
    /// The payloads that folding changed as they were, tagged with their row. Usually few.
    original: Packed,
}

impl Block {
    fn payload(&self, row: usize) -> &str {
        self.original
            .entries
            .binary_search_by(|entry| (entry.tag as usize).cmp(&row))
            .map_or_else(|_| self.folded.get(row), |at| self.original.get(at))
    }

    fn payloads(&self) -> impl Iterator<Item = &str> {
        let mut original = self.original.entries.iter().enumerate().peekable();
        (0..self.folded.entries.len()).map(move |row| {
            original
                .next_if(|(_, entry)| entry.tag as usize == row)
                .map_or_else(|| self.folded.get(row), |(at, _)| self.original.get(at))
        })
    }

    /// Rows whose payload matches or whose route is among the matching `routes`.
    fn search(&self, filter: &Filter, needle: Option<&Finder<'_>>, routes: &[bool]) -> Hits {
        let mut hits = Hits(array::from_fn(|_| 0));
        if let Some(needle) = needle {
            self.folded.find(needle, |row| hits.insert(row));
            if matches!(
                filter,
                Filter::Plain {
                    case_sensitive: true,
                    ..
                }
            ) {
                for entry in &self.original.entries {
                    hits.remove(entry.tag as usize);
                }
                self.original
                    .find(needle, |at| hits.insert(self.original.entries[at].tag as usize));
            }
        }
        if routes.contains(&true) {
            for (row, entry) in self.folded.entries.iter().enumerate() {
                if routes[entry.tag as usize] {
                    hits.insert(row);
                }
            }
        }
        if needle.is_none() {
            for (row, payload) in self.payloads().enumerate() {
                if !hits.contains(row) && filter.matches(payload) {
                    hits.insert(row);
                }
            }
        }
        hits
    }
}

/// A type and target pair with the number of rules that use it.
struct Route {
    kind: RuleType,
    proxy: String,
    rules: usize,
}

pub(super) struct RuleView<'a> {
    pub(super) kind: &'a str,
    pub(super) payload: &'a str,
    pub(super) proxy: &'a str,
}

#[derive(Default)]
pub(in crate::ui) struct RuleBook {
    pub(in crate::ui) counts: HashMap<String, usize>,
    pub(in crate::ui) default: Option<String>,
    blocks: Vec<Block>,
    routes: Vec<Route>,
    len: usize,
    index_bytes: usize,
}

impl RuleBook {
    pub(in crate::ui) const fn len(&self) -> usize {
        self.len
    }

    /// Bytes a case-insensitive literal search may have to visit.
    pub(super) const fn index_bytes(&self) -> usize {
        self.index_bytes
    }

    pub(super) fn get(&self, index: usize) -> Option<RuleView<'_>> {
        let block = self.blocks.get(index / ROWS)?;
        let row = index % ROWS;
        let route = &self.routes[block.folded.entries.get(row)?.tag as usize];
        Some(RuleView {
            kind: route.kind.as_str(),
            payload: block.payload(row),
            proxy: &route.proxy,
        })
    }

    /// Rows with a payload, target or type that matches, in order.
    pub(super) fn search(&self, filter: &Filter) -> Vec<u32> {
        let routes: Vec<bool> = self
            .routes
            .iter()
            .map(|route| filter.matches(&route.proxy) || filter.matches(route.kind.as_str()))
            .collect();
        if routes.iter().all(|matched| *matched) {
            return (0..).take(self.len).collect();
        }
        let needle = match filter {
            Filter::Plain { query, .. } if !query.contains('\0') => Some(Finder::new(query)),
            _ => None,
        };
        let hits: Vec<_> = self
            .blocks
            .iter()
            .map(|block| block.search(filter, needle.as_ref(), &routes))
            .collect();
        let mut rows = Vec::with_capacity(hits.iter().map(Hits::len).sum());
        for (hits, first) in hits.iter().zip((0..).step_by(ROWS)) {
            rows.extend(hits.rows().map(|row| first + row));
        }
        rows
    }
}

/// Packs rules in the order they arrive.
#[derive(Default)]
pub(super) struct Builder {
    book: RuleBook,
    /// Route numbers by target, then type.
    known: HashMap<String, HashMap<String, u32>>,
    folded: Packer,
    original: Packer,
}

impl Builder {
    pub(super) fn push(&mut self, rule: RuleRef<'_>) -> anyhow::Result<()> {
        let row = self.folded.entries.len();
        // Search results number rows with `u32` as well.
        u32::try_from(self.book.len + row)?;
        let payload = &*rule.payload;
        let folded = if payload
            .bytes()
            .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
        {
            Cow::Borrowed(payload)
        } else {
            Cow::Owned(payload.to_lowercase())
        };
        if folded != payload {
            self.original.push(payload, u32::try_from(row)?)?;
        }
        let route = self.route(rule.rule_type, &rule.proxy)?;
        self.folded.push(&folded, route)?;
        if row + 1 == ROWS {
            self.seal();
        }
        Ok(())
    }

    fn route(&mut self, kind: RuleType, proxy: &str) -> anyhow::Result<u32> {
        // Neighbouring rules mostly share a route.
        let previous = self.folded.entries.last().map(|entry| entry.tag).filter(|route| {
            let route = &self.book.routes[*route as usize];
            route.kind == kind && route.proxy == proxy
        });
        let known = previous.or_else(|| self.known.get(proxy)?.get(kind.as_str()).copied());
        if let Some(route) = known {
            self.book.routes[route as usize].rules += 1;
            return Ok(route);
        }
        let route = u32::try_from(self.book.routes.len())?;
        if kind == RuleType::Match && self.book.default.is_none() {
            self.book.default = Some(proxy.to_owned());
        }
        self.known
            .entry(proxy.to_owned())
            .or_default()
            .insert(kind.as_str().to_owned(), route);
        self.book.routes.push(Route {
            kind,
            proxy: proxy.to_owned(),
            rules: 1,
        });
        Ok(route)
    }

    fn seal(&mut self) {
        let block = Block {
            folded: self.folded.pack(),
            original: self.original.pack(),
        };
        self.book.len += block.folded.entries.len();
        self.book.index_bytes += block.folded.text.len() + size_of_val(&*block.folded.entries);
        self.book.blocks.push(block);
    }

    pub(super) fn finish(mut self) -> RuleBook {
        if !self.folded.entries.is_empty() {
            self.seal();
        }
        for route in &self.book.routes {
            *self.book.counts.entry(route.proxy.clone()).or_default() += route.rules;
        }
        self.book
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(rules: &[(RuleType, String, &str)]) -> RuleBook {
        let mut book = Builder::default();
        for (kind, payload, proxy) in rules {
            book.push(RuleRef {
                rule_type: kind.clone(),
                payload: payload.into(),
                proxy: (*proxy).into(),
            })
            .unwrap();
        }
        book.finish()
    }

    /// Compares against matching every field of every rule, across block boundaries.
    #[test]
    fn search_matches_a_plain_scan_of_every_field() {
        let kinds = [
            RuleType::DomainSuffix,
            RuleType::GeoIP,
            RuleType::Unknown("Новый".to_owned()),
        ];
        let payloads = [
            "alpha-ALPHA",
            "example",
            "EXAMPLE",
            "νέο",
            "ΟΔΟΣ",
            "ΑΣΑ",
            "İstanbul",
            "\u{212a}elvin",
            "",
            "nul\0Byte",
            "WeChat.exe",
            "10.0.0.0/8",
            "节点",
        ];
        let proxies = ["alpha", "Beta", "DIRECT", "节点 A"];
        let mut rules: Vec<_> = (0..ROWS * 2 + 77)
            .map(|i| {
                (
                    kinds[i / 5 % 3].clone(),
                    format!(
                        "{}{}",
                        payloads[i % payloads.len()],
                        if i % 3 == 0 { i.to_string() } else { String::new() }
                    ),
                    proxies[i / 7 % proxies.len()],
                )
            })
            .collect();
        rules.push((RuleType::Match, String::new(), "Final"));
        rules.push((RuleType::Match, String::new(), "Later"));
        let book = book(&rules);

        for (i, (kind, payload, proxy)) in rules.iter().enumerate() {
            let rule = book.get(i).unwrap();
            assert_eq!(
                (rule.kind, rule.payload, rule.proxy),
                (kind.as_str(), payload.as_str(), *proxy)
            );
        }
        assert!(book.get(rules.len()).is_none());
        assert_eq!(book.len(), rules.len());
        assert_eq!(book.default.as_deref(), Some("Final"));
        for proxy in proxies {
            assert_eq!(
                book.counts.get(proxy),
                Some(&rules.iter().filter(|rule| rule.2 == proxy).count())
            );
        }

        let mut filters = vec![Filter::All, Filter::Invalid];
        for query in [
            "",
            "a",
            "alpha",
            "Alpha",
            "EXAMPLE",
            "example4",
            "eb",
            "domain",
            "Suffix",
            "geo",
            "НОВ",
            "Нов",
            "νΈΟ",
            "σ",
            "Σ",
            "ΑΣ",
            "ας",
            "οδος",
            "i̇",
            "k",
            "K",
            "\u{212a}",
            "\0",
            "l\0b",
            "l\0B",
            "WeChat",
            "节点",
            "节点 a",
            "final",
            "ta",
            "4096",
            "8191",
            "8192",
            "not found",
        ] {
            filters.push(Filter::Plain {
                query: query.to_lowercase(),
                case_sensitive: false,
            });
            filters.push(Filter::Plain {
                query: query.to_owned(),
                case_sensitive: true,
            });
        }
        for pattern in [
            "^$",
            r"(?i)\balpha\b",
            r"\bexample\b",
            "^[0-9.]+/8",
            "Match|409[56]$",
            r"(?i)σ$",
        ] {
            filters.push(Filter::Pattern(regex::Regex::new(pattern).unwrap()));
        }
        for filter in filters {
            let expected: Vec<_> = (0_u32..)
                .zip(&rules)
                .filter(|(_, (kind, payload, proxy))| {
                    filter.matches(payload) || filter.matches(proxy) || filter.matches(kind.as_str())
                })
                .map(|(i, _)| i)
                .collect();
            let label = match &filter {
                Filter::Plain { query, case_sensitive } => format!("{query:?}, case sensitive: {case_sensitive}"),
                Filter::Pattern(pattern) => pattern.to_string(),
                Filter::All | Filter::Invalid => String::new(),
            };
            assert!(book.search(&filter) == expected, "{label}");
        }
        assert!(
            RuleBook::default()
                .search(&Filter::Plain {
                    query: "a".into(),
                    case_sensitive: false
                })
                .is_empty()
        );
    }
}
