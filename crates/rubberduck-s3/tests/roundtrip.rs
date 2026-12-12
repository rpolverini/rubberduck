//! Runs only when RUBBERDUCK_TEST_{ENDPOINT,REGION,BUCKET,ACCESS_KEY_ID,SECRET_ACCESS_KEY}
//! are set (point them at a throwaway bucket). Otherwise it passes without doing anything.

use rubberduck_core::Backend;
use rubberduck_s3::{S3Backend, S3Config};

fn env(k: &str) -> Option<String> {
    std::env::var(format!("RUBBERDUCK_TEST_{k}"))
        .ok()
        .filter(|v| !v.is_empty())
}

#[tokio::test]
async fn upload_list_download_delete() {
    let (Some(endpoint), Some(region), Some(bucket), Some(access_key_id), Some(secret)) = (
        env("ENDPOINT"),
        env("REGION"),
        env("BUCKET"),
        env("ACCESS_KEY_ID"),
        env("SECRET_ACCESS_KEY"),
    ) else {
        eprintln!("skipped: RUBBERDUCK_TEST_* not set");
        return;
    };
    let be = S3Backend::connect(
        &S3Config {
            endpoint,
            region,
            bucket,
            access_key_id,
        },
        &secret,
    )
    .unwrap();

    let dir = format!("rubberduck-test-{}/", std::process::id());
    let tmp = std::env::temp_dir();
    let src = tmp.join(format!("rd-src-{}", std::process::id()));
    let dst = tmp.join(format!("rd-dst-{}", std::process::id()));
    // 20 MiB: forces a multipart upload and three ranged reads.
    let data: Vec<u8> = (0..20 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&src, &data).unwrap();

    be.mkdir(&dir).await.unwrap();
    be.upload(&src, &format!("{dir}big.bin")).await.unwrap();

    let listing = be.list(&dir).await.unwrap();
    let big = listing
        .iter()
        .find(|e| e.name == "big.bin")
        .expect("uploaded file is listed");
    assert!(!big.is_dir);
    assert_eq!(big.size, data.len() as u64);

    be.download(&format!("{dir}big.bin"), &dst).await.unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), data);
    assert!(
        !tmp.join(format!("rd-dst-{}.part", std::process::id()))
            .exists()
    );

    be.delete(&dir).await.unwrap();
    assert!(be.list(&dir).await.unwrap().is_empty());
    assert!(
        be.delete("").await.is_err(),
        "must refuse to wipe the bucket"
    );

    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&dst);
}
