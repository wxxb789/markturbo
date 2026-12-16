//! Platform image-binding proofs: the real Win32 namespace freeze, the real
//! job-attach failure path, and Unix sealed-image immutability.

#[cfg(any(windows, target_os = "linux"))]
use std::fs;
#[cfg(windows)]
use std::path::Path;
#[cfg(any(windows, target_os = "linux"))]
use std::path::PathBuf;

use super::Stubs;

#[cfg(windows)]
fn suspended_stub(candidate: &Path) -> std::process::Child {
    use std::os::windows::process::CommandExt as _;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(candidate)
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("a suspended stub")
}

#[cfg(windows)]
#[test]
fn job_attachment_failure_terminates_the_suspended_child_before_it_runs() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("childsleep");
    let child = suspended_stub(&candidate);
    let outcome = super::super::launch::start_for_test(child);
    assert!(outcome.is_err(), "the failing attach fails closed");
    assert!(
        !stubs.any_spawned(),
        "the suspended process was terminated, not resumed: {:?}",
        stubs.sentinels()
    );
}

#[cfg(windows)]
#[test]
fn a_held_image_refuses_in_place_write_delete_and_ancestor_rename() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let image = super::super::launch::FrozenImage::open(&candidate).expect("a frozen image");
    assert!(
        fs::OpenOptions::new().write(true).open(&candidate).is_err(),
        "share-read-only refuses the write"
    );
    assert!(fs::remove_file(&candidate).is_err(), "delete is refused");
    let root = stubs.directory.path().to_path_buf();
    let moved = PathBuf::from(format!("{}-moved", root.display()));
    assert!(
        fs::rename(&root, &moved).is_err(),
        "an ancestor without FILE_SHARE_DELETE cannot be renamed"
    );
    drop(image);
}

#[cfg(windows)]
#[test]
fn the_same_path_after_a_swap_is_a_different_file_object() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let original_bytes = fs::read(&candidate).expect("the verified bytes");
    let original = fs::File::open(&candidate).expect("a shared handle to the original");
    let kept = candidate.with_extension("kept");
    fs::rename(&candidate, &kept).expect("a shared handle allows the rename");
    fs::write(&candidate, b"a different image object").expect("the replacement");
    let replacement = fs::File::open(&candidate).expect("a handle to the replacement");
    assert!(
        !super::super::launch::same_object_for_test(&original, &replacement)
            .expect("both objects have a FileIdInfo identity"),
        "same path, different 128-bit FileId must not compare equal"
    );
    let image = super::super::launch::FrozenImage::open(&candidate).expect("the replacement image");
    assert!(
        !super::super::launch::same_object_at_path_for_test(&image, &kept)
            .expect("both objects have a FileIdInfo identity"),
        "the verified object is not the one the old path held"
    );
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    hasher.update(&original_bytes);
    assert_ne!(
        image.digest(),
        <[u8; 32]>::from(hasher.finalize()),
        "the swapped object's bytes differ from the verified digest"
    );
}

#[cfg(windows)]
#[test]
fn a_disk_swap_between_prepare_and_launch_is_refused() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let image = super::super::launch::FrozenImage::open(&candidate).expect("a frozen image");
    let verified = image.digest();
    let replacement = stubs.directory.path().join("replacement.exe");
    fs::write(&replacement, b"swapped bytes that must never load").expect("a replacement file");
    assert!(
        fs::rename(&replacement, &candidate).is_err(),
        "FILE_SHARE_READ only refuses a replacement rename"
    );
    assert!(
        fs::write(&candidate, b"swapped in place").is_err(),
        "the held leaf refuses an in-place write"
    );
    assert!(
        fs::remove_file(&candidate).is_err(),
        "the held leaf refuses delete"
    );
    image
        .verify_unchanged()
        .expect("the final launch verification still names the verified object");
    assert_eq!(image.digest(), verified, "the bytes are unchanged");
    assert!(
        !super::super::launch::same_object_at_path_for_test(&image, &replacement)
            .expect("both objects have a FileIdInfo identity"),
        "the would-be replacement is not the verified object"
    );
}

#[cfg(windows)]
#[test]
fn a_junction_on_the_path_is_refused() {
    let directory = tempfile::tempdir().expect("a probe root");
    let real = directory.path().join("real");
    fs::create_dir(&real).expect("a real directory");
    let stubs = Stubs::new();
    let stub = real.join("stub-echo.exe");
    fs::copy(stubs.compiled(), &stub).expect("a stub copy");
    let link = directory.path().join("link");
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&real)
        .status()
        .expect("mklink runs");
    assert!(status.success(), "the junction is created");
    assert_eq!(
        super::super::launch::freeze_ancestors_for_test(&link.join("stub-echo.exe")).unwrap_err(),
        super::super::AgentEditError::ImageIdentityUnavailable,
        "a real reparse component is refused at the handle boundary"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_sealed_image_refuses_writes_and_truncation() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    let image = super::super::launch::FrozenImage::open(&candidate).expect("a sealed image");
    use std::io::Write as _;
    let mut file = std::fs::File::from(image.test_clone_fd().expect("a duplicate descriptor"));
    assert!(
        file.write_all(b"mutation").is_err(),
        "sealed against writes"
    );
    assert!(file.set_len(0).is_err(), "sealed against truncation");
    assert_eq!(
        image.digest(),
        stubs.images.last().expect("the trusted copy").sha256()
    );
}

#[cfg(all(unix, not(target_os = "linux")))]
#[test]
fn unix_without_sealed_images_fails_closed() {
    let mut stubs = Stubs::new();
    let candidate = stubs.mode("echo");
    assert_eq!(
        super::super::launch::FrozenImage::open(&candidate).unwrap_err(),
        super::super::AgentEditError::ImageIdentityUnavailable
    );
}
