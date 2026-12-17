use super::*;

#[test]
fn action_argument_pads_with_zeros_and_rejects_oversize_images() {
    let mut import = MemoryImport {
        tool: "tool".into(),
        action: "load".into(),
        label: "Load".into(),
        address_bits: 2,
        data_bits: 32,
        argument_prefix: "words:".into(),
    };
    let mut contents = MemoryContents::default();
    contents.fill(1, 3, 0xab);
    assert_eq!(
        argument(&import, &contents).as_deref(),
        Some("words:0 ab ab 0")
    );
    import.address_bits = 8;
    contents.fill(0, 256, u32::MAX);
    assert!(argument(&import, &contents).is_none());
    import.address_bits = 32;
    assert!(argument(&import, &contents).is_none());
}
