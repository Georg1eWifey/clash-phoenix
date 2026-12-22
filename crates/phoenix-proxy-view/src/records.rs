use serde::Serialize;
use tristr::alias::String;

use crate::ProxyNodeView;

/// Position of a node in its view's [`ProxyRecords`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct RecordId(u32);

/// Core nodes ordered by their unique name, then the provider nodes that members refer to.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ProxyRecords {
    nodes: Vec<ProxyNodeView>,
    core: usize,
}

/// Provider nodes may share a name, so only an id identifies every node.
pub trait RecordKey {
    fn position(&self, records: &ProxyRecords) -> Option<usize>;
}

impl RecordKey for RecordId {
    fn position(&self, _: &ProxyRecords) -> Option<usize> {
        usize::try_from(self.0).ok()
    }
}

/// The name of a Core node.
impl RecordKey for str {
    fn position(&self, records: &ProxyRecords) -> Option<usize> {
        records.nodes[..records.core]
            .binary_search_by(|node| node.name.as_str().cmp(self))
            .ok()
    }
}

impl ProxyRecords {
    pub(crate) fn new(mut core_nodes: Vec<ProxyNodeView>) -> Self {
        core_nodes.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Self {
            core: core_nodes.len(),
            nodes: core_nodes,
        }
    }

    pub(crate) fn push(&mut self, node: ProxyNodeView) -> RecordId {
        let id = record_id(self.nodes.len());
        self.nodes.push(node);
        id
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
    }

    pub(crate) fn core_ids(&self) -> impl Iterator<Item = (&String, RecordId)> {
        let core = self.nodes[..self.core].iter().enumerate();
        core.map(|(index, node)| (&node.name, record_id(index)))
    }

    pub fn get<K: RecordKey + ?Sized>(&self, key: &K) -> Option<&ProxyNodeView> {
        self.nodes.get(key.position(self)?)
    }

    /// The Core node called `name`.
    pub fn core(&self, name: &str) -> Option<(RecordId, &ProxyNodeView)> {
        let index = name.position(self)?;
        Some((record_id(index), self.nodes.get(index)?))
    }

    pub const fn len(&self) -> usize {
        self.nodes.len()
    }

    pub const fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

fn record_id(index: usize) -> RecordId {
    RecordId(u32::try_from(index).expect("a view holds fewer than 2^32 nodes"))
}
