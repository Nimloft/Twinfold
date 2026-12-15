//! Importing folder pairs from Microsoft SyncToy 2.x.
//!
//! SyncToy keeps its folder pairs in %LOCALAPPDATA%\Microsoft\SyncToy\2.0\SyncToyData.dat,
//! written with .NET's BinaryFormatter (the format Microsoft documents as MS-NRBF). This
//! reads that format generically, then picks out objects that have a left folder and a
//! right folder. If the structure isn't what's expected, it falls back to pairing up the
//! folder paths found in the file, in order.
//!
//! SyncToy's own internal names aren't documented, so the action (Synchronize, Echo,
//! Contribute) is a best guess that the import screen asks you to check.

use crate::model::Mode;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

/// A folder pair found in SyncToy's data.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncToyPair {
    pub name: String,
    pub left: String,
    pub right: String,
    pub mode: Mode,
    /// False when the action couldn't be read and `mode` is only a default.
    pub mode_known: bool,
    pub active: bool,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

/// Where SyncToy 2.x keeps its folder pairs for the current user.
pub fn synctoy_data_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Microsoft").join("SyncToy").join("2.0").join("SyncToyData.dat"))
}

/// Reads SyncToy's folder pairs from the bytes of a SyncToyData.dat file.
pub fn parse_synctoy(bytes: &[u8]) -> Result<Vec<SyncToyPair>, String> {
    let mut r = Nrbf::new(bytes);
    let parsed = r.read_all();
    let mut pairs = match parsed {
        Ok(()) => r.pairs(),
        Err(_) => vec![],
    };
    if pairs.is_empty() {
        pairs = fallback_pairs(&r.all_strings(bytes));
    }
    if pairs.is_empty() {
        return Err("Couldn't find any folder pairs in that file. Is it SyncToy's SyncToyData.dat?".into());
    }
    Ok(pairs)
}

// ---------- MS-NRBF ----------

/// A value as stored. Some kinds are read only to get past them; Debug shows them all.
#[allow(dead_code)]
#[derive(Debug, Clone)]
enum V {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// An object defined elsewhere in the stream (a class, array or string).
    Ref(i32),
    Other,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
enum Obj {
    Class { name: String, members: Vec<(String, V)> },
    Array(Vec<V>),
    Str(String),
}

/// How a class's members are laid out: names, and for each a binary type (with its
/// primitive type when it's a primitive).
#[derive(Debug, Clone)]
struct ClassMeta {
    name: String,
    members: Vec<String>,
    /// None = untyped (every value is a record).
    types: Option<Vec<(u8, u8)>>,
}

struct Nrbf<'a> {
    b: &'a [u8],
    pos: usize,
    objects: HashMap<i32, Obj>,
    metas: HashMap<i32, ClassMeta>,
    depth: usize,
}

type R<T> = Result<T, String>;

impl<'a> Nrbf<'a> {
    fn new(b: &'a [u8]) -> Self {
        Nrbf { b, pos: 0, objects: HashMap::new(), metas: HashMap::new(), depth: 0 }
    }

    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("unexpected end of file")?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn i32(&mut self) -> R<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn count(&mut self) -> R<usize> {
        let n = self.i32()?;
        usize::try_from(n).ok().filter(|n| *n <= 10_000_000).ok_or_else(|| format!("bad count {n}"))
    }
    fn lps(&mut self) -> R<String> {
        let mut len: usize = 0;
        for shift in (0..35).step_by(7) {
            let byte = self.u8()?;
            len |= ((byte & 0x7F) as usize) << shift;
            if byte & 0x80 == 0 {
                return Ok(String::from_utf8_lossy(self.take(len)?).into_owned());
            }
        }
        Err("bad string length".into())
    }

    fn primitive(&mut self, kind: u8) -> R<V> {
        Ok(match kind {
            1 => V::Bool(self.u8()? != 0),
            2 => V::Int(self.u8()? as i64),
            3 => {
                // A UTF-8 character: 1 to 4 bytes.
                let first = self.u8()?;
                let extra = match first {
                    0xF0..=0xFF => 3,
                    0xE0..=0xEF => 2,
                    0xC0..=0xDF => 1,
                    _ => 0,
                };
                self.take(extra)?;
                V::Other
            }
            5 | 18 => V::Str(self.lps()?),
            6 => V::Float(f64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            7 => V::Int(i16::from_le_bytes(self.take(2)?.try_into().unwrap()) as i64),
            8 => V::Int(self.i32()? as i64),
            9 | 12 | 13 => V::Int(i64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            10 => V::Int(self.u8()? as i8 as i64),
            11 => V::Float(f32::from_le_bytes(self.take(4)?.try_into().unwrap()) as f64),
            14 => V::Int(u16::from_le_bytes(self.take(2)?.try_into().unwrap()) as i64),
            15 => V::Int(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as i64),
            16 => V::Int(u64::from_le_bytes(self.take(8)?.try_into().unwrap()) as i64),
            17 => V::Null,
            k => return Err(format!("unknown primitive type {k}")),
        })
    }

    fn class_info(&mut self) -> R<(i32, String, Vec<String>)> {
        let id = self.i32()?;
        let name = self.lps()?;
        let n = self.count()?;
        let members = (0..n).map(|_| self.lps()).collect::<R<Vec<_>>>()?;
        Ok((id, name, members))
    }

    fn type_info(&mut self, n: usize) -> R<Vec<(u8, u8)>> {
        let kinds = self.take(n)?.to_vec();
        kinds
            .into_iter()
            .map(|k| {
                let extra = match k {
                    0 | 7 => self.u8()?,
                    3 => {
                        self.lps()?;
                        0
                    }
                    4 => {
                        self.lps()?;
                        self.i32()?;
                        0
                    }
                    1 | 2 | 5 | 6 => 0,
                    k => return Err(format!("unknown member type {k}")),
                };
                Ok((k, extra))
            })
            .collect()
    }

    /// Values of a class's members, then the object is stored under `id`.
    fn class_values(&mut self, id: i32, meta: ClassMeta) -> R<V> {
        let mut members = vec![];
        for (i, name) in meta.members.iter().enumerate() {
            let v = match meta.types.as_ref().map(|t| t[i]) {
                Some((0, prim)) => self.primitive(prim)?,
                _ => self.record_value()?,
            };
            members.push((name.clone(), v));
        }
        self.objects.insert(id, Obj::Class { name: meta.name.clone(), members });
        self.metas.insert(id, meta);
        Ok(V::Ref(id))
    }

    /// Array elements: records, with runs of nulls folded.
    fn elements(&mut self, n: usize, prim: Option<u8>) -> R<Vec<V>> {
        let mut out = Vec::with_capacity(n.min(4096));
        while out.len() < n {
            if let Some(p) = prim {
                out.push(self.primitive(p)?);
                continue;
            }
            let kind = self.u8()?;
            match kind {
                13 => {
                    let c = self.u8()? as usize;
                    out.extend(std::iter::repeat_n(V::Null, c));
                }
                14 => {
                    let c = self.count()?;
                    out.extend(std::iter::repeat_n(V::Null, c));
                }
                k => out.push(self.record(k)?),
            }
        }
        Ok(out)
    }

    fn record_value(&mut self) -> R<V> {
        let kind = self.u8()?;
        self.record(kind)
    }

    /// Reads one record whose type byte was `kind`.
    fn record(&mut self, kind: u8) -> R<V> {
        self.depth += 1;
        if self.depth > 200 {
            return Err("nested too deeply".into());
        }
        let v = self.record_inner(kind);
        self.depth -= 1;
        v
    }

    fn record_inner(&mut self, kind: u8) -> R<V> {
        match kind {
            0 => {
                self.take(16)?;
                Ok(V::Other)
            }
            12 => {
                self.i32()?;
                self.lps()?;
                // A library record is followed by the record it introduces.
                self.record_value()
            }
            1 => {
                let id = self.i32()?;
                let meta_id = self.i32()?;
                let meta = self.metas.get(&meta_id).cloned().ok_or("reference to an unknown class")?;
                self.class_values(id, meta)
            }
            2 | 3 => {
                let (id, name, members) = self.class_info()?;
                if kind == 3 {
                    self.i32()?;
                }
                self.class_values(id, ClassMeta { name, members, types: None })
            }
            4 | 5 => {
                let (id, name, members) = self.class_info()?;
                let types = self.type_info(members.len())?;
                if kind == 5 {
                    self.i32()?;
                }
                self.class_values(id, ClassMeta { name, members, types: Some(types) })
            }
            6 => {
                let id = self.i32()?;
                let s = self.lps()?;
                self.objects.insert(id, Obj::Str(s.clone()));
                Ok(V::Str(s))
            }
            7 => {
                let id = self.i32()?;
                let shape = self.u8()?;
                let rank = self.count()?;
                let mut total: usize = 1;
                for _ in 0..rank {
                    total = total.saturating_mul(self.count()?);
                }
                if matches!(shape, 3..=5) {
                    self.take(4 * rank)?;
                }
                let t = self.type_info(1)?[0];
                let items = self.elements(total, (t.0 == 0).then_some(t.1))?;
                self.objects.insert(id, Obj::Array(items));
                Ok(V::Ref(id))
            }
            8 => {
                let p = self.u8()?;
                self.primitive(p)
            }
            9 => Ok(V::Ref(self.i32()?)),
            10 => Ok(V::Null),
            11 => Ok(V::Other),
            13 => {
                self.u8()?;
                Ok(V::Null)
            }
            14 => {
                self.i32()?;
                Ok(V::Null)
            }
            15 => {
                let id = self.i32()?;
                let n = self.count()?;
                let p = self.u8()?;
                let items = self.elements(n, Some(p))?;
                self.objects.insert(id, Obj::Array(items));
                Ok(V::Ref(id))
            }
            16 | 17 => {
                let id = self.i32()?;
                let n = self.count()?;
                let items = self.elements(n, None)?;
                self.objects.insert(id, Obj::Array(items));
                Ok(V::Ref(id))
            }
            k => Err(format!("unknown record type {k}")),
        }
    }

    /// Reads every top-level record up to the end marker.
    fn read_all(&mut self) -> R<()> {
        while self.pos < self.b.len() {
            let kind = self.u8()?;
            if kind == 11 {
                return Ok(());
            }
            self.record(kind)?;
        }
        Ok(())
    }

    fn text(&self, v: &V) -> Option<String> {
        match v {
            V::Str(s) => Some(s.clone()),
            V::Ref(id) => match self.objects.get(id) {
                Some(Obj::Str(s)) => Some(s.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// An enum's number (enums are classes with one member, value__), or a plain number.
    fn number(&self, v: &V) -> Option<i64> {
        match v {
            V::Int(n) => Some(*n),
            V::Ref(id) => match self.objects.get(id) {
                Some(Obj::Class { members, .. }) => members.iter().find_map(|(_, v)| match v {
                    V::Int(n) => Some(*n),
                    _ => None,
                }),
                _ => None,
            },
            _ => None,
        }
    }

    /// Finds the objects that look like folder pairs.
    fn pairs(&self) -> Vec<SyncToyPair> {
        let mut ids: Vec<&i32> = self.objects.keys().collect();
        ids.sort();
        let mut out = vec![];
        for id in ids {
            let Some(Obj::Class { members, .. }) = self.objects.get(id) else { continue };
            let field = |want: &[&str], avoid: &[&str]| {
                members.iter().find(|(n, _)| {
                    let n = n.to_lowercase();
                    want.iter().all(|w| n.contains(w)) && !avoid.iter().any(|a| n.contains(a))
                })
            };
            let path = |side: &str| {
                field(&[side], &["guid", "id"]).and_then(|(_, v)| self.text(v)).filter(|s| looks_like_path(s))
            };
            let (Some(left), Some(right)) = (path("left"), path("right")) else { continue };
            let name = field(&["name"], &["left", "right", "folder", "file"])
                .and_then(|(_, v)| self.text(v))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| folder_name(&left));
            let action = ["action", "mode", "operation", "synctype"]
                .iter()
                .find_map(|w| field(&[w], &[]))
                .map(|(_, v)| v);
            let (mode, mode_known) = match action {
                Some(v) => match self.text(v).map(|s| s.to_lowercase()) {
                    Some(s) if s.contains("echo") => (Mode::Echo, true),
                    Some(s) if s.contains("contrib") => (Mode::Contribute, true),
                    Some(s) if s.contains("sync") => (Mode::Synchronize, true),
                    _ => match self.number(v) {
                        // The order SyncToy lists them in.
                        Some(0) => (Mode::Synchronize, true),
                        Some(1) => (Mode::Echo, true),
                        Some(2) => (Mode::Contribute, true),
                        _ => (Mode::Synchronize, false),
                    },
                },
                None => (Mode::Synchronize, false),
            };
            let active = field(&["active"], &[]).map(|(_, v)| !matches!(v, V::Bool(false))).unwrap_or(true);
            let patterns = |w: &str| {
                field(&[w], &[]).and_then(|(_, v)| self.text(v)).map(|s| split_patterns(&s)).unwrap_or_default()
            };
            out.push(SyncToyPair {
                name,
                left,
                right,
                mode,
                mode_known,
                active,
                include: patterns("include"),
                exclude: patterns("exclude"),
            });
        }
        out
    }

    /// Every string in the file, in order: from the records read so far, or, if the
    /// file couldn't be read as a whole, by scanning for length-prefixed text.
    fn all_strings(&self, bytes: &[u8]) -> Vec<String> {
        let mut out = vec![];
        let mut i = 0;
        while i < bytes.len() {
            // BinaryObjectString: 0x06, a 4-byte id, a length, the text.
            if bytes[i] == 6 && i + 6 < bytes.len() {
                let mut len = 0usize;
                let mut j = i + 5;
                let mut ok = false;
                for shift in (0..21).step_by(7) {
                    let Some(&b) = bytes.get(j) else { break };
                    len |= ((b & 0x7F) as usize) << shift;
                    j += 1;
                    if b & 0x80 == 0 {
                        ok = true;
                        break;
                    }
                }
                if ok && len > 0 && j + len <= bytes.len() {
                    if let Ok(s) = std::str::from_utf8(&bytes[j..j + len]) {
                        out.push(s.to_string());
                        i = j + len;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out
    }
}

fn looks_like_path(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || (s.starts_with(r"\\") && s.len() > 3)
}

fn folder_name(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// SyncToy filters are lists like "*.jpg;*.png". "*" and "*.*" mean everything.
fn split_patterns(s: &str) -> Vec<String> {
    s.split([';', ',', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty() && *p != "*" && *p != "*.*")
        .map(str::to_string)
        .collect()
}

/// Last resort: folder paths in the order they appear, two by two; the text just before
/// each pair is taken as its name.
fn fallback_pairs(strings: &[String]) -> Vec<SyncToyPair> {
    let mut out = vec![];
    let mut i = 0;
    while i + 1 < strings.len() {
        if looks_like_path(&strings[i]) && looks_like_path(&strings[i + 1]) && strings[i] != strings[i + 1] {
            let name = i
                .checked_sub(1)
                .map(|j| strings[j].clone())
                .filter(|s| !looks_like_path(s) && !s.trim().is_empty() && s.len() < 100 && !s.contains('.'))
                .unwrap_or_else(|| folder_name(&strings[i]));
            out.push(SyncToyPair {
                name,
                left: strings[i].clone(),
                right: strings[i + 1].clone(),
                mode: Mode::Synchronize,
                mode_known: false,
                active: true,
                include: vec![],
                exclude: vec![],
            });
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes MS-NRBF records, the way .NET's BinaryFormatter does.
    #[derive(Default)]
    struct W(Vec<u8>);
    impl W {
        fn u8(&mut self, b: u8) -> &mut Self {
            self.0.push(b);
            self
        }
        fn i32(&mut self, n: i32) -> &mut Self {
            self.0.extend_from_slice(&n.to_le_bytes());
            self
        }
        fn s(&mut self, s: &str) -> &mut Self {
            let mut n = s.len();
            loop {
                let b = (n & 0x7F) as u8;
                n >>= 7;
                self.0.push(if n > 0 { b | 0x80 } else { b });
                if n == 0 {
                    break;
                }
            }
            self.0.extend_from_slice(s.as_bytes());
            self
        }
    }

    fn sample() -> Vec<u8> {
        let mut w = W::default();
        // Header, then the library the classes live in.
        w.u8(0).i32(1).i32(-1).i32(1).i32(0);
        w.u8(12).i32(2).s("SyncToyEngine, Version=2.1.0.0, Culture=neutral, PublicKeyToken=null");
        // Root: a list (System class) holding an array of pairs.
        w.u8(4).i32(1).s("System.Collections.ArrayList").i32(2).s("_items").s("_size");
        w.u8(5).u8(0).u8(8); // _items: object array; _size: Int32
        w.u8(9).i32(3).i32(2); // _items → object 3; _size = 2
        w.u8(16).i32(3).i32(3); // the array, 3 slots
        // Pair 1, with member types.
        w.u8(5).i32(4).s("SyncToy.FolderPair").i32(6)
            .s("_name").s("_leftFolder").s("_rightFolder").s("_syncMode").s("_active").s("_excludeFilter");
        w.u8(1).u8(1).u8(1).u8(4).u8(0).u8(1);
        w.s("SyncToy.SyncMode").i32(2).u8(1); // _syncMode's class; _active is a Boolean
        w.i32(2);
        w.u8(6).i32(5).s("Photos");
        w.u8(6).i32(6).s(r"C:\Users\me\Pictures");
        w.u8(6).i32(7).s(r"E:\Backup\Pictures");
        // The enum: a class with value__ = 1 (Echo).
        w.u8(5).i32(8).s("SyncToy.SyncMode").i32(1).s("value__").u8(0).u8(8).i32(2).i32(1);
        w.u8(1); // _active = true
        w.u8(6).i32(9).s("*.tmp;Thumbs.db");
        // Pair 2 reuses pair 1's layout; its right folder is a reference.
        w.u8(1).i32(10).i32(4);
        w.u8(6).i32(11).s("Work");
        w.u8(6).i32(12).s(r"\\nas\work");
        w.u8(9).i32(13);
        w.u8(1).i32(14).i32(8).i32(2); // Contribute
        w.u8(0); // _active = false
        w.u8(10); // no exclude filter
        w.u8(10); // third slot empty
        w.u8(6).i32(13).s(r"D:\Work copy");
        w.u8(11);
        w.0
    }

    #[test]
    fn reads_folder_pairs_from_binaryformatter_data() {
        let pairs = parse_synctoy(&sample()).unwrap();
        assert_eq!(pairs.len(), 2, "{pairs:#?}");
        assert_eq!(pairs[0].name, "Photos");
        assert_eq!(pairs[0].left, r"C:\Users\me\Pictures");
        assert_eq!(pairs[0].right, r"E:\Backup\Pictures");
        assert_eq!(pairs[0].mode, Mode::Echo);
        assert!(pairs[0].mode_known && pairs[0].active);
        assert_eq!(pairs[0].exclude, vec!["*.tmp", "Thumbs.db"]);
        assert_eq!(pairs[1].name, "Work");
        assert_eq!(pairs[1].right, r"D:\Work copy", "resolved through a reference");
        assert_eq!(pairs[1].mode, Mode::Contribute);
        assert!(!pairs[1].active);
    }

    #[test]
    fn falls_back_to_paths_in_order_when_the_layout_is_unknown() {
        let mut w = W::default();
        w.u8(6).i32(50).s("Music").u8(6).i32(51).s(r"D:\Music").u8(6).i32(52).s(r"F:\Music");
        let mut garbage = vec![0xFFu8, 0x13];
        garbage.extend(w.0);
        let pairs = parse_synctoy(&garbage).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!((pairs[0].name.as_str(), pairs[0].left.as_str(), pairs[0].right.as_str()), ("Music", r"D:\Music", r"F:\Music"));
        assert!(!pairs[0].mode_known);
        assert!(parse_synctoy(b"not a synctoy file").is_err());
    }
}
