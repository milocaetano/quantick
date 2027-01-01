use super::*;

/// At a replay's last print the day is summed for the strip and for
/// `session.replay`, summed again after a later close, and gone after a seek
/// back.
#[test]
fn a_finished_replay_sums_its_day_for_the_strip_and_the_read() {
    use quantick_replay::clock::ReplayControl;
    use quantick_replay::clock::ReplayTransport as _;

    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    let scratch = crate::scratch::ScratchDir::new("replay-day-strip");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(scratch.path().to_path_buf());
    let text = "# quantick,csv,1\n# symbol=ABC\n# timezone=+00:00\n\
                Date,Time,Price,Volume,Side\n\
                2026-03-16,12:00:00.000,100,1,B\n\
                2026-03-16,12:05:00.000,101,1,B\n";
    let session = quantick_replay::Session::from_text(
        std::path::Path::new("ABC_2026-03-16.csv"),
        text,
        quantick_replay::ParseOptions::default(),
    )
    .expect("fixture session parses");
    let at = session.day_start_ms();
    with_config(&mut app, |tab, config| {
        tab.open_replay(
            config,
            quantick_feed::ReplayRequest {
                session: std::sync::Arc::new(session),
                options: quantick_feed::ReplayOptions {
                    autoplay: false,
                    ..Default::default()
                },
            },
        )
    });

    let directory = open_cockpit_gateway(&mut app, &ctx, "replay-day-strip");
    let mut observer = connect(&directory, &options("observer", &[]));
    let seek = |app: &mut QuantickApp, to: f32, finished: bool| {
        assert!(
            app.active_tab_mut()
                .port
                .send_control(ReplayControl::SeekToFraction(to))
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            run_frame(app, &ctx);
            let replay = app.active_tab().link.replay.as_ref();
            if replay.is_some_and(|replay| replay.status.finished == finished) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "the seek landed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let trade = |app: &mut QuantickApp, id: u64| {
        let paper = &mut app.active_tab_mut().paper;
        let print = |agg_id: u64| quantick_engine::Trade {
            agg_id,
            timestamp_ms: at + i64::try_from(agg_id).expect("small ids"),
            price: rust_decimal::Decimal::ONE_HUNDRED,
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        };
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(id));
        paper.market(quantick_engine::Side::Sell);
        paper.on_trade(&print(id + 1));
    };
    let mut read = |app: &mut QuantickApp| {
        let (response, _) = unkeyed_call(
            app,
            &mut observer,
            "snapshot.read",
            json!({ "scopes": ["session.replay"] }),
        );
        let value = success_result(&response)["scopes"]["session.replay"]["value"].clone();
        let line = (app.active_tab().link.replay.as_ref()).and_then(|replay| replay.result_line());
        assert_eq!(
            value["tabs"][0]["session"]["result"].as_str(),
            line.as_deref(),
            "the read says what the strip says"
        );
        line
    };

    seek(&mut app, 1.0, true);
    trade(&mut app, 10);
    run_frame(&mut app, &ctx);
    let first = read(&mut app).expect("a line at the last print");
    assert!(first.contains("1 trades"), "{first}");
    trade(&mut app, 20);
    run_frame(&mut app, &ctx);
    let late = read(&mut app).expect("still there");
    assert!(late.contains("2 trades"), "{late}");
    seek(&mut app, 0.0, false);
    assert_eq!(read(&mut app), None);
    close_test_gateway(&mut app, &ctx, &directory);
}
