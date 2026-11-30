//! BUILD-QUICK-TESTS: the flora table's `get_in` / `apply_in` answer as `get` / `apply` do.

#[path = "../../../cubarium-voxel/tests/support/registry_split.rs"]
mod split;

#[test]
fn get_in_and_apply_in_answer_as_get_and_apply_on_the_flora_table() {
    let n = split::get_in_and_apply_in_agree(cubarium_voxel_flora::registry(), &cubarium_voxel_flora::FloraConfig::default(), 150);
    assert!(n > 150, "only {n} paths checked");
}
