use super::*;

struct Tree(std::path::PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn new(tag: &str) -> Tree {
        let root = std::env::temp_dir().join(format!("diescope-kfd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Tree(root)
    }

    fn node(&self, n: u32, props: &str) {
        let d = self.0.join(format!("topology/nodes/{n}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("properties"), props).unwrap();
    }

    fn nodes(&self) -> Vec<Node> {
        gpus(&self.0.join("topology/nodes"))
    }
}

fn two_gpus(tag: &str) -> Tree {
    let t = Tree::new(tag);
    t.node(
        0,
        "cpu_cores_count 26\nsimd_count 0\nlocation_id 0\ndomain 0\n",
    );
    t.node(
        1,
        "simd_count 1216\nlocation_id 65280\ndomain 0\nunique_id 2712737904512120212\n",
    );
    t.node(
        2,
        "simd_count 1216\nlocation_id 64768\ndomain 0\nunique_id 6434234331751463654\n",
    );
    t
}

#[test]
fn the_topology_lists_gpus_in_node_order_with_their_hsa_ids() {
    let t = two_gpus("topology");
    let nodes = t.nodes();
    assert_eq!(nodes.len(), 2);
    assert_eq!(
        nodes.iter().map(|n| n.location_id).collect::<Vec<_>>(),
        [0xff00, 0xfd00]
    );
    let n = node_at(&nodes, 0, 0xfd00).unwrap();
    assert_eq!(n.hsa_uuid().as_deref(), Some("GPU-594afe08e1ab3ae6"));
    assert!(node_at(&nodes, 1, 0xfd00).is_none());
    assert!(gpus(&t.0.join("missing")).is_empty());
}

#[test]
fn a_zero_or_missing_unique_id_is_no_hsa_id() {
    let t = Tree::new("ids");
    t.node(1, "simd_count 304\nlocation_id 3072\ndomain 0\n");
    t.node(
        2,
        "simd_count 304\nlocation_id 3328\ndomain 0\nunique_id 0\n",
    );
    let nodes = t.nodes();
    assert_eq!(nodes[0].hsa_uuid(), None);
    assert_eq!(nodes[1].hsa_uuid(), None);
}

#[test]
fn a_node_that_cant_be_read_or_parsed_is_not_a_gpu() {
    let t = Tree::new("unreadable");
    t.node(1, "simd_count 304\nlocation_id 3072\ndomain 0\n");
    t.node(2, "location_id 3328\ndomain 0\n");
    t.node(3, "simd_count 304\ndomain 0\n");
    t.node(4, "simd_count 304\nlocation_id 3328\n");
    t.node(5, "simd_count many\nlocation_id 3328\ndomain 0\n");
    t.node(6, "simd_count 304\nlocation_id 4294967296\ndomain 0\n");
    t.node(7, "simd_count 304\nlocation_id 3328\ndomain 4294967296\n");
    t.node(8, "");
    let nodes = t.0.join("topology/nodes");
    std::fs::create_dir_all(nodes.join("9")).unwrap();
    std::fs::create_dir_all(nodes.join("not-a-node")).unwrap();
    std::fs::write(nodes.join("not-a-node/properties"), "simd_count 304\n").unwrap();
    let found = t.nodes();
    assert_eq!(found.len(), 1, "only node 1 reads whole: {found:?}");
    assert_eq!(found[0].location_id, 3072);
}

#[test]
fn the_child_is_pinned_by_hsa_uuid_unless_it_cant_be() {
    let t = two_gpus("child");
    let nodes = t.nodes();
    assert_eq!(
        child_pin(&nodes, "0000:fd:00.0").as_deref(),
        Some("GPU-594afe08e1ab3ae6")
    );
    assert_eq!(child_pin(&nodes, "0000:ab:00.0"), None);
    assert_eq!(child_pin(&nodes, "nonsense"), None);
}

#[test]
fn a_partitioned_gpu_gets_no_pin() {
    let p = Tree::new("partitions");
    p.node(
        1,
        "simd_count 304\nlocation_id 50176\ndomain 0\nunique_id 7\n",
    );
    p.node(
        2,
        "simd_count 304\nlocation_id 50177\ndomain 0\nunique_id 8\n",
    );
    let parts = p.nodes();
    assert!(partitioned(&parts, 0, 50176));
    assert_eq!(child_pin(&parts, "0000:c4:00.0"), None);
    assert!(!partitioned(&two_gpus("whole").nodes(), 0, 0xfd00));
}
