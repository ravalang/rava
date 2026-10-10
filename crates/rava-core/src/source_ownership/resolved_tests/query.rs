use super::*;

#[test]
fn metered_local_queries_keep_the_original_representative_and_equivalent_snapshots() {
    let (mut store, source, inputs) = fixture();
    let copied = equivalent(&mut store, &source);
    let representative = source.snapshot.clone();
    let physical = copied.snapshot.clone();
    let key = source.declarations[0].key.clone();
    let table = SourceOwnershipTable::new_resolved(vec![source], vec![copied], inputs).unwrap();
    let original = table.declaration(&key).unwrap();
    let metered = table
        .declaration_with_work(&key, &mut |_| Ok::<(), usize>(()))
        .unwrap()
        .unwrap();
    assert!(std::ptr::eq(original.key(), metered.key()));
    assert!(std::ptr::eq(original.owner(), metered.owner()));
    assert!(std::ptr::eq(original.snapshot(), metered.snapshot()));
    assert!(std::ptr::eq(metered.snapshot(), representative.as_ref()));
    let original_module = table.module(&key.module).unwrap();
    let metered_module = table
        .module_with_work(&key.module, &mut |_| Ok::<(), usize>(()))
        .unwrap()
        .unwrap();
    assert!(std::ptr::eq(
        original_module.owner(),
        metered_module.owner()
    ));
    assert!(std::ptr::eq(
        original_module.snapshot(),
        metered_module.snapshot()
    ));
    assert_eq!(
        table.owner(physical.file(), physical.revision()),
        Some(metered.owner())
    );
    assert!(std::ptr::eq(
        table
            .snapshot(physical.file(), physical.revision())
            .unwrap(),
        physical.as_ref(),
    ));
    assert!(std::ptr::eq(
        table
            .declaration_at(&key, physical.file(), physical.revision())
            .unwrap()
            .snapshot(),
        physical.as_ref(),
    ));
}
