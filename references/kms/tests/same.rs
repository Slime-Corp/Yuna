//! What Yuna wrote of the kernel's headers is what they say.

use yuna_kms::connector_name;
use yuna_kms::uapi::{NUMBERS, STRUCTURES};

/// Yuna's account, each number with what it is, in the order of `build.rs`.
fn ours() -> Vec<(String, u64)> {
    let mut account = Vec::new();
    for structure in STRUCTURES {
        let name = structure.name;
        account.push((format!("the size of {name}"), structure.size as u64));
        for field in structure.fields {
            account.push((
                format!("where {name}.{} begins", field.name),
                field.offset as u64,
            ));
            account.push((
                format!("the size of {name}.{}", field.name),
                field.size as u64,
            ));
        }
    }
    account.extend(
        NUMBERS
            .iter()
            .map(|(name, number)| ((*name).to_owned(), *number)),
    );
    account
}

fn compare(whose: &str, theirs: &[u64]) {
    let ours = ours();
    assert_eq!(ours.len(), theirs.len(), "{whose} counts as many");
    for ((what, ours), theirs) in ours.iter().zip(theirs) {
        assert_eq!(ours, theirs, "{what}, by {whose}");
    }
}

#[test]
fn every_structure_and_number_is_the_kernels() {
    compare("the kernel's headers", yuna_kms_reference::of_the_kernel());
}

#[test]
fn every_structure_and_number_is_libdrms() {
    compare("libdrm's headers", yuna_kms_reference::of_libdrm());
}

#[test]
fn a_connector_has_the_name_that_libdrm_gives() {
    let mut known = 0;
    for kind in 0..64 {
        if let Some(theirs) = yuna_kms_reference::connector_kind(kind) {
            assert_eq!(
                connector_name(kind, 3),
                format!("{theirs}-3"),
                "kind {kind}"
            );
            known += 1;
        }
    }
    assert!(known > 20, "libdrm knows {known}");
}
