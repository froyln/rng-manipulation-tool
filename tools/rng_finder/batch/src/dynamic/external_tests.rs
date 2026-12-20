use super::Session;
use crate::Result;
use std::{
    fs,
    time::{Duration, Instant},
};
use tempfile::tempdir;

#[test]
fn registered_session_requires_existing_scratch_outside_the_checkout() -> Result<()> {
    let directory = tempdir()?;
    let root = directory.path().canonicalize()?;
    let checkout = root.join("checkout");
    let tool = checkout.join("tools/rng_finder");
    fs::create_dir_all(&tool)?;
    let outside = root.join("scratch");
    fs::create_dir(&outside)?;

    Session::registered(&tool, &outside)?;
    let nested = checkout.join("nested-scratch");
    fs::create_dir(&nested)?;
    assert!(Session::registered(&tool, &nested).is_err());
    assert!(Session::registered(&tool, &tool).is_err());
    assert!(Session::registered(&root.join("missing-tool"), &outside).is_err());
    let missing = root.join("missing-scratch");
    assert!(Session::registered(&tool, &missing).is_err());
    assert!(!missing.exists());
    let file = root.join("file");
    fs::write(&file, b"keep")?;
    assert!(Session::registered(&tool, &file).is_err());
    assert_eq!(fs::read(file)?, b"keep");

    #[cfg(unix)]
    {
        let outside_alias = root.join("outside-alias");
        std::os::unix::fs::symlink(&outside, &outside_alias)?;
        Session::registered(&tool, &outside_alias)?;

        let alias = root.join("nested-alias");
        std::os::unix::fs::symlink(&nested, &alias)?;
        assert!(Session::registered(&tool, &alias).is_err());
        assert!(alias.is_symlink());
    }
    assert_eq!(fs::read_dir(outside)?.count(), 0);
    assert_eq!(fs::read_dir(nested)?.count(), 0);
    Ok(())
}

#[test]
fn registered_inventory_rejects_missing_binding_before_reserving_scratch() -> Result<()> {
    let directory = tempdir()?;
    let root = directory.path().canonicalize()?;
    let tool = root.join("checkout/tools/rng_finder");
    let scratch = root.join("scratch");
    fs::create_dir_all(&tool)?;
    fs::create_dir(&scratch)?;
    let mut session = Session::registered(&tool, &scratch)?;
    let error = session
        .inventory(
            0,
            &[(0, 1, 0)],
            Instant::now() + Duration::from_secs(2),
            || false,
            |_| panic!("inventory reached preparation without a registered binding"),
            |_| panic!("inventory accepted a capture without a registered binding"),
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "Dynamic population binding unavailable");
    assert_eq!(fs::read_dir(scratch)?.count(), 0);
    assert_eq!(fs::read_dir(tool)?.count(), 0);
    Ok(())
}
