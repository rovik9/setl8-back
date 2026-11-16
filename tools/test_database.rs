// Shared test-only guard. Production executable URL rules remain unchanged.
pub fn url() -> String {
    let url = std::env::var("SETL8_TEST_DATABASE_URL").expect("dedicated test URL required");
    let expected = if std::env::var("SETL8_ISOLATED_TESTS").as_deref() == Ok("milestone5") {
        "postgresql://127.0.0.1:55449/setl8_back_local"
    } else {
        "postgresql://127.0.0.1:55438/setl8_back_local"
    };
    assert_eq!(url, expected, "refuse unexpected test database");
    url
}
pub async fn store() -> setl8_storage::Store {
    let store = setl8_storage::Store::connect(&url()).await.unwrap();
    if std::env::var("SETL8_ISOLATED_TESTS").as_deref() == Ok("milestone5") {
        let marker: Option<String> =
            sqlx::query_scalar("SELECT current_setting('setl8.validation_fixture',true)")
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(
            marker.as_deref(),
            Some("milestone5"),
            "refuse non-fixture cluster"
        );
    }
    store.migrate().await.unwrap();
    store
}
