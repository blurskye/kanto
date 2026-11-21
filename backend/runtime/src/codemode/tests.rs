use super::*;
use serde_json::json;

async fn eval(code: &str) -> Result<Output> {
    run(
        code,
        &[],
        tokio::time::Instant::now() + Duration::from_secs(5),
        |name, args| async move {
            Ok(format!(
                "{name}:{}",
                args["path"].as_str().unwrap_or_default()
            ))
        },
        std::future::pending(),
    )
    .await
}

#[tokio::test]
async fn each_call_starts_fresh() {
    eval("let counter = 40; const increment = 2; function answer() { return counter + increment; } globalThis.label = 'ok'; await Promise.resolve();").await.unwrap();
    assert_eq!(
        eval("[typeof counter, typeof increment, typeof answer, typeof label]")
            .await
            .unwrap()
            .result,
        json!(["undefined", "undefined", "undefined", "undefined"])
    );
}

#[tokio::test]
async fn parallel_calls_and_shorthand() {
    let output = eval("await Promise.all([file.read('a'), file.read({path:'b'})])")
        .await
        .unwrap();
    assert_eq!(output.result, json!(["file_read:a", "file_read:b"]));
}

#[tokio::test]
async fn cpu_budget_interrupts_and_next_call_works() {
    let result = drive(
        "while(true){}",
        &[],
        vec![],
        tokio::time::Instant::now() + Duration::from_secs(5),
        |_, _| async { Ok(Value::Null) },
        std::future::pending(),
        false,
        Duration::from_millis(20),
    )
    .await;
    assert!(result.unwrap_err().to_string().contains("interrupted"));
    assert_eq!(eval("1 + 1").await.unwrap().result, 2);
}

#[tokio::test]
async fn errors_have_stacks_and_output_is_bounded() {
    let error = eval("function fail(){throw new Error('broken')} fail()")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("broken") && error.contains("fail"),
        "{error}"
    );
    assert!(text(
        eval("console.warn('hello'); 'x'.repeat(40000)")
            .await
            .unwrap()
    )
    .ends_with("(output cut at 30000 characters)"));
}

#[tokio::test]
async fn user_ask_waits_and_script_continues_with_answer() {
    let output = run("let answer = await user.ask({questions:[{question:'Proceed?',options:[{label:'Yes'},{label:'No'}]}]}); answer + ' then continued'", &["ask_user".into()], tokio::time::Instant::now() + Duration::from_secs(5), |name, args| async move {
        assert_eq!(name, "ask_user");
        assert_eq!(args["questions"][0]["question"], "Proceed?");
        tokio::time::sleep(Duration::from_millis(30)).await;
        Ok("Yes".into())
    }, std::future::pending()).await.unwrap();
    assert_eq!(output.result, "Yes then continued");
}

#[tokio::test]
async fn host_wait_is_not_cpu_time_and_parallel_calls_really_overlap() {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let output = drive(
        "await Promise.all([file.read('a'),file.read('b')])",
        &[],
        vec![],
        tokio::time::Instant::now() + Duration::from_secs(5),
        |_, _| {
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                tokio::time::sleep(Duration::from_millis(80)).await;
                Ok(json!("ok"))
            }
        },
        std::future::pending(),
        false,
        Duration::from_millis(30),
    )
    .await
    .unwrap();
    assert_eq!(output.result, json!(["ok", "ok"]));
}
