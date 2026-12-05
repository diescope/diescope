//! What the amdgpu driver's KFD shows in sysfs: its topology, each GPU's PCI location
//! and unique ID. The format is the kernel's (`drivers/gpu/drm/amd/amdkfd/kfd_topology.c`);
//! the tests read fixture trees in it. The sampler child's GPU pin reads it here.

use std::path::Path;

/// Where KFD lists its topology nodes, CPUs and GPUs.
pub(crate) const NODES: &str = "/sys/class/kfd/kfd/topology/nodes";

/// One GPU in KFD's topology.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Node {
    pub(crate) domain: u32,
    /// bus << 8 | device << 3 | function.
    pub(crate) location_id: u32,
    /// The ID HSA names the GPU by; 0 is no ID (ROCm shows it as GPU-XX).
    pub(crate) unique_id: u64,
}

impl Node {
    /// The GPU's ID as HSA names it, for `ROCR_VISIBLE_DEVICES`: "GPU-" and the unique
    /// ID in hex, as rocminfo prints it. `None` without a unique ID.
    pub(crate) fn hsa_uuid(&self) -> Option<String> {
        (self.unique_id != 0).then(|| format!("GPU-{:016x}", self.unique_id))
    }
}

/// The value of `key` in a KFD properties file: lines of "key value".
fn property(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(' ')?;
        (k == key).then(|| v.trim().parse().ok()).flatten()
    })
}

/// The GPUs among the KFD topology nodes in `nodes` (`NODES` on a machine), in node
/// order, which is the order ROCr numbers GPUs in. CPU nodes, with no SIMDs, are left out.
pub(crate) fn gpus(nodes: &Path) -> Vec<Node> {
    let mut found: Vec<(u32, Node)> = std::fs::read_dir(nodes)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            let n: u32 = e.file_name().to_str()?.parse().ok()?;
            let props = std::fs::read_to_string(e.path().join("properties")).ok()?;
            if property(&props, "simd_count")? == 0 {
                return None;
            }
            Some((
                n,
                Node {
                    domain: u32::try_from(property(&props, "domain")?).ok()?,
                    location_id: u32::try_from(property(&props, "location_id")?).ok()?,
                    unique_id: property(&props, "unique_id").unwrap_or(0),
                },
            ))
        })
        .collect();
    found.sort_by_key(|(n, _)| *n);
    found.into_iter().map(|(_, node)| node).collect()
}

/// The topology node of the GPU at PCI `domain` and `location_id`.
pub(crate) fn node_at(nodes: &[Node], domain: u32, location_id: u32) -> Option<&Node> {
    nodes
        .iter()
        .find(|n| n.domain == domain && n.location_id == location_id)
}

/// Whether the GPU at PCI `domain` and `location_id` is partitioned: CPX and DPX
/// partitions of one GPU are nodes that differ only by PCI function.
fn partitioned(nodes: &[Node], domain: u32, location_id: u32) -> bool {
    let device = |n: &Node| (n.domain, n.location_id >> 3);
    nodes
        .iter()
        .filter(|n| device(n) == (domain, location_id >> 3))
        .count()
        > 1
}

/// The `ROCR_VISIBLE_DEVICES` value that shows the sampler child only the GPU at PCI
/// `bus_id`: its HSA ID. `None` (the child sees every GPU and picks its own by PCI
/// location) when the topology doesn't list it, it has no unique ID, or it's partitioned,
/// where the counters refuse it with their own message.
pub(crate) fn child_pin(nodes: &[Node], bus_id: &str) -> Option<String> {
    let (domain, location_id) = super::location(bus_id).ok()?;
    if partitioned(nodes, domain, location_id) {
        return None;
    }
    node_at(nodes, domain, location_id)?.hsa_uuid()
}

#[cfg(test)]
mod tests;
