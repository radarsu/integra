//! `object_store` on the S3 server a Blood test runs.

use futures_util::TryStreamExt;
use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use object_store::path::Path;
use object_store::{Error, ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, UpdateVersion};

use crate::{Failure, ensure, sample};

pub async fn client(port: u16) -> Result<(), Failure> {
    let store = AmazonS3Builder::new()
        .with_bucket_name("worlds")
        .with_region("eu-central-1")
        .with_endpoint(format!("http://127.0.0.1:{port}"))
        .with_allow_http(true)
        .with_access_key_id("AKIDEXAMPLE")
        .with_secret_access_key("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY")
        .with_config(AmazonS3ConfigKey::DisableBulkDelete, "true")
        .build()?;
    let put = |text: Vec<u8>| PutPayload::from(text);
    let odd = Path::parse("theirs/a b+c&d=é'(1)")?;
    store.put(&odd, put(sample(70_000, 1))).await?;
    ensure(store.get(&odd).await?.bytes().await? == sample(70_000, 1), "an object read back is another")?;
    for i in 0..25 {
        store.put(&Path::from(format!("theirs/many/{i:02}")), put(vec![i])).await?;
    }
    let listed: Vec<Path> = store.list(Some(&Path::from("theirs/many"))).map_ok(|m| m.location).try_collect().await?;
    ensure(listed.len() == 25, &format!("listed {} of 25", listed.len()))?;

    let head = Path::from("theirs/head");
    let create = PutOptions { mode: PutMode::Create, ..Default::default() };
    let made = store.put_opts(&head, put(b"one".to_vec()), create.clone()).await?;
    let again = store.put_opts(&head, put(b"two".to_vec()), create).await;
    ensure(matches!(again, Err(Error::AlreadyExists { .. })), "an object was created twice")?;
    let update = |e_tag| PutOptions { mode: PutMode::Update(UpdateVersion { e_tag, version: None }), ..Default::default() };
    store.put_opts(&head, put(b"two".to_vec()), update(made.e_tag.clone())).await?;
    let stale = store.put_opts(&head, put(b"three".to_vec()), update(made.e_tag)).await;
    ensure(matches!(stale, Err(Error::Precondition { .. })), "a stale update went through")?;

    store.delete(&head).await?;
    ensure(matches!(store.get(&head).await, Err(Error::NotFound { .. })), "a deleted object is there")
}
