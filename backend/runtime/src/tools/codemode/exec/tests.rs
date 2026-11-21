use super::*;
#[tokio::test]
async fn script_deadline_is_rechecked_after_waiting_for_authority() {
    let inherited: crate::projects::effect::LiveAuthority = std::sync::Arc::new(|| {
        Box::pin(async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            Ok(())
        })
    });
    let deadline = tokio::time::Instant::now() + Duration::from_millis(10);
    let check =
        crate::tools::dispatch::scope_effect(inherited, async { script_authority(deadline) }).await;
    assert!(check().await.is_err());
}
