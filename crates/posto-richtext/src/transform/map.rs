//! Position mapping, ProseMirror's `StepMap` and `Mapping`.

const DEL_BEFORE: u8 = 1;
const DEL_AFTER: u8 = 2;
const DEL_ACROSS: u8 = 4;
const DEL_SIDE: u8 = 8;

/// Which side a position sticks to when content is inserted exactly there:
/// `-1` stays before the insertion, `1` moves after it.
pub type Assoc = i8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recover {
    index: usize,
    offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapResult {
    pub pos: usize,
    del_info: u8,
    pub recover: Option<Recover>,
}

impl MapResult {
    /// The position's side was deleted.
    pub fn deleted(&self) -> bool {
        self.del_info & DEL_SIDE > 0
    }

    pub fn deleted_before(&self) -> bool {
        self.del_info & (DEL_BEFORE | DEL_ACROSS) > 0
    }

    pub fn deleted_after(&self) -> bool {
        self.del_info & (DEL_AFTER | DEL_ACROSS) > 0
    }

    pub fn deleted_across(&self) -> bool {
        self.del_info & DEL_ACROSS > 0
    }
}

/// One step's changes as `(start, old_size, new_size)` ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepMap {
    ranges: Vec<[usize; 3]>,
    inverted: bool,
}

impl StepMap {
    pub fn new(ranges: Vec<[usize; 3]>) -> StepMap {
        StepMap {
            ranges,
            inverted: false,
        }
    }

    pub fn empty() -> StepMap {
        StepMap::default()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    fn sizes(&self, range: &[usize; 3]) -> (usize, usize) {
        if self.inverted {
            (range[2], range[1])
        } else {
            (range[1], range[2])
        }
    }

    pub fn recover(&self, recover: Recover) -> usize {
        let mut diff: isize = 0;
        if !self.inverted {
            for range in &self.ranges[..recover.index] {
                diff += range[2] as isize - range[1] as isize;
            }
        }
        (self.ranges[recover.index][0] as isize + diff) as usize + recover.offset
    }

    pub fn map(&self, pos: usize, assoc: Assoc) -> usize {
        self.map_inner(pos, assoc).pos
    }

    pub fn map_result(&self, pos: usize, assoc: Assoc) -> MapResult {
        self.map_inner(pos, assoc)
    }

    fn map_inner(&self, pos: usize, assoc: Assoc) -> MapResult {
        let mut diff: isize = 0;
        for (index, range) in self.ranges.iter().enumerate() {
            let start = (range[0] as isize - if self.inverted { diff } else { 0 }) as usize;
            if start > pos {
                break;
            }
            let (old_size, new_size) = self.sizes(range);
            let end = start + old_size;
            if pos <= end {
                let side = if old_size == 0 {
                    assoc
                } else if pos == start {
                    -1
                } else if pos == end {
                    1
                } else {
                    assoc
                };
                let result = (start as isize + diff) as usize + if side < 0 { 0 } else { new_size };
                let recover = if pos == (if assoc < 0 { start } else { end }) {
                    None
                } else {
                    Some(Recover {
                        index,
                        offset: pos - start,
                    })
                };
                let mut del = if old_size == 0 {
                    // Unlike in ProseMirror, where what's inserted before a node
                    // counts as deleting it, and undo loses changes to it.
                    0
                } else if pos == start {
                    DEL_AFTER
                } else if pos == end {
                    DEL_BEFORE
                } else {
                    DEL_ACROSS
                };
                if if assoc < 0 { pos != start } else { pos != end } {
                    del |= DEL_SIDE;
                }
                return MapResult {
                    pos: result,
                    del_info: del,
                    recover,
                };
            }
            diff += new_size as isize - old_size as isize;
        }
        MapResult {
            pos: (pos as isize + diff) as usize,
            del_info: 0,
            recover: None,
        }
    }

    pub fn touches(&self, pos: usize, recover: Recover) -> bool {
        let mut diff: isize = 0;
        for (index, range) in self.ranges.iter().enumerate() {
            let start = (range[0] as isize - if self.inverted { diff } else { 0 }) as usize;
            if start > pos {
                break;
            }
            let (old_size, new_size) = self.sizes(range);
            if pos <= start + old_size && index == recover.index {
                return true;
            }
            diff += new_size as isize - old_size as isize;
        }
        false
    }

    /// Calls `f(old_start, old_end, new_start, new_end)` for each range.
    pub fn for_each(&self, mut f: impl FnMut(usize, usize, usize, usize)) {
        let mut diff: isize = 0;
        for range in &self.ranges {
            let start = range[0];
            let old_start = (start as isize - if self.inverted { diff } else { 0 }) as usize;
            let new_start = (start as isize + if self.inverted { 0 } else { diff }) as usize;
            let (old_size, new_size) = self.sizes(range);
            f(
                old_start,
                old_start + old_size,
                new_start,
                new_start + new_size,
            );
            diff += new_size as isize - old_size as isize;
        }
    }

    pub fn invert(&self) -> StepMap {
        StepMap {
            ranges: self.ranges.clone(),
            inverted: !self.inverted,
        }
    }

    pub fn offset(n: isize) -> StepMap {
        if n == 0 {
            StepMap::empty()
        } else if n < 0 {
            StepMap::new(vec![[0, (-n) as usize, 0]])
        } else {
            StepMap::new(vec![[0, 0, n as usize]])
        }
    }
}

/// A pipeline of step maps, with optional mirror pairs that let positions
/// deleted by one step and restored by its inverse map back exactly.
#[derive(Clone, Debug, Default)]
pub struct Mapping {
    maps: Vec<StepMap>,
    mirror: Vec<(usize, usize)>,
    pub from: usize,
    pub to: usize,
}

impl Mapping {
    pub fn new() -> Mapping {
        Mapping::default()
    }

    pub fn from_maps(maps: Vec<StepMap>) -> Mapping {
        let to = maps.len();
        Mapping {
            maps,
            mirror: Vec::new(),
            from: 0,
            to,
        }
    }

    pub fn maps(&self) -> &[StepMap] {
        &self.maps
    }

    pub fn slice(&self, from: usize, to: usize) -> Mapping {
        Mapping {
            maps: self.maps.clone(),
            mirror: self.mirror.clone(),
            from,
            to,
        }
    }

    pub fn slice_from(&self, from: usize) -> Mapping {
        self.slice(from, self.maps.len())
    }

    pub fn append_map(&mut self, map: StepMap, mirrors: Option<usize>) {
        self.maps.push(map);
        self.to = self.maps.len();
        if let Some(mirrors) = mirrors {
            self.set_mirror(self.maps.len() - 1, mirrors);
        }
    }

    pub fn append_mapping(&mut self, mapping: &Mapping) {
        let start_size = self.maps.len();
        for (index, map) in mapping.maps.iter().enumerate() {
            let mirror = mapping.get_mirror(index).filter(|mirror| *mirror < index);
            self.append_map(map.clone(), mirror.map(|mirror| start_size + mirror));
        }
    }

    pub fn get_mirror(&self, n: usize) -> Option<usize> {
        for &(a, b) in &self.mirror {
            if a == n {
                return Some(b);
            }
            if b == n {
                return Some(a);
            }
        }
        None
    }

    pub fn set_mirror(&mut self, n: usize, m: usize) {
        self.mirror.push((n, m));
    }

    pub fn append_mapping_inverted(&mut self, mapping: &Mapping) {
        let total_size = self.maps.len() + mapping.maps.len();
        for index in (0..mapping.maps.len()).rev() {
            let mirror = mapping
                .get_mirror(index)
                .filter(|mirror| *mirror > index)
                .map(|mirror| total_size - mirror - 1);
            self.append_map(mapping.maps[index].invert(), mirror);
        }
    }

    pub fn invert(&self) -> Mapping {
        let mut inverse = Mapping::new();
        inverse.append_mapping_inverted(self);
        inverse
    }

    pub fn map(&self, pos: usize, assoc: Assoc) -> usize {
        if self.mirror.is_empty() {
            let mut pos = pos;
            for map in &self.maps[self.from..self.to] {
                pos = map.map(pos, assoc);
            }
            return pos;
        }
        self.map_result(pos, assoc).pos
    }

    pub fn map_result(&self, pos: usize, assoc: Assoc) -> MapResult {
        let mut del_info = 0;
        let mut pos = pos;
        let mut index = self.from;
        while index < self.to {
            let map = &self.maps[index];
            let result = map.map_result(pos, assoc);
            if let Some(recover) = result.recover {
                if let Some(corr) = self.get_mirror(index) {
                    if corr > index && corr < self.to {
                        index = corr;
                        pos = self.maps[corr].recover(recover);
                        index += 1;
                        continue;
                    }
                }
            }
            del_info |= result.del_info;
            pos = result.pos;
            index += 1;
        }
        MapResult {
            pos,
            del_info,
            recover: None,
        }
    }
}

/// Anything positions can be mapped through.
pub trait Mappable {
    fn map_pos(&self, pos: usize, assoc: Assoc) -> usize;
    fn map_pos_result(&self, pos: usize, assoc: Assoc) -> MapResult;
}

impl Mappable for StepMap {
    fn map_pos(&self, pos: usize, assoc: Assoc) -> usize {
        self.map(pos, assoc)
    }

    fn map_pos_result(&self, pos: usize, assoc: Assoc) -> MapResult {
        self.map_result(pos, assoc)
    }
}

impl Mappable for Mapping {
    fn map_pos(&self, pos: usize, assoc: Assoc) -> usize {
        self.map(pos, assoc)
    }

    fn map_pos_result(&self, pos: usize, assoc: Assoc) -> MapResult {
        self.map_result(pos, assoc)
    }
}
