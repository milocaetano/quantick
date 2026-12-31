use super::*;

/// A name of this test's own, removed with it.
struct Own(String);

impl Drop for Own {
    fn drop(&mut self) {
        let _ = delete(&self.0);
    }
}

#[test]
fn a_secret_is_kept_replaced_and_removed() {
    let own = Own(format!("quantick-test/{}/credentials", std::process::id()));
    assert_eq!(read(&own.0), Ok(None));
    write(&own.0, b"first-canary").unwrap();
    write(&own.0, b"second-canary").unwrap();
    assert_eq!(read(&own.0), Ok(Some(b"second-canary".to_vec())));
    delete(&own.0).unwrap();
    delete(&own.0).unwrap();
    assert_eq!(read(&own.0), Ok(None));
}
