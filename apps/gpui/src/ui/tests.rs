use super::{Desktop, install_keys};
use crate::{core_bridge::CoreBridge, paths::AppPaths, preferences::PreferenceStore};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, ScrollDelta, TestAppContext, Window,
    WindowBounds, WindowOptions,
    component::WindowExt as _,
    point, px, size,
    test::{TestAppContextExt as _, TestWindowExt as _},
};
use std::time::Duration;

async fn open(cx: &mut TestAppContext) -> (tempfile::TempDir, AnyWindowHandle, Entity<Desktop>) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths {
        database: dir.path().join("history.sqlite3"),
        ui_preferences: dir.path().join("prefs.json"),
        vad_asset: dir.path().join("unused.onnx"),
    };
    let bridge = CoreBridge::start(&paths).unwrap();
    let prefs = PreferenceStore::new(paths.ui_preferences);
    let (window, view) = cx
        .update(|cx| {
            gpui_kit::init(cx);
            install_keys(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(1120.), px(720.)),
                    ))),
                    ..Default::default()
                },
                cx,
                move |w, cx| cx.new(|cx| Desktop::new(bridge, prefs, w, cx)),
            )
        })
        .await
        .unwrap();
    cx.wait_for(window, Duration::from_secs(5), |_, cx| view.read(cx).ready)
        .await;
    (dir, window, view)
}
#[gpui_kit::test]
async fn history_accepts_japanese_text(cx: &mut TestAppContext) {
    let (_dir, w, view) = open(cx).await;
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        w.click("history-search", cx);
        w.input("会議", cx);
        assert_eq!(w.find("history-search").value(), Some("会議"));
    })
    .unwrap();
    cx.update(|cx| assert_eq!(view.read(cx).query.query.as_deref(), Some("会議")));
}
#[gpui_kit::test]
async fn new_session_without_model_offers_settings(cx: &mut TestAppContext) {
    let (_dir, w, _view) = open(cx).await;
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        w.click("new", cx);
        assert!(w.has_active_dialog(cx));
        w.render_frame(cx);
        w.click("open-settings", cx);
        assert!(w.has_active_dialog(cx));
        w.press("escape", cx);
        assert!(!w.has_active_dialog(cx));
    })
    .unwrap();
}
#[gpui_kit::test]
async fn export_only_close_can_be_canceled(cx: &mut TestAppContext) {
    use reco_core::api_types::AppEvent;
    let (_dir, w, v) = open(cx).await;
    cx.update_window(w, |_, w, cx| {
        v.update(cx, |s, cx| {
            s.ingest(
                AppEvent::CloseConfirmationRequired {
                    sequence: "1".into(),
                    active_session_id: None,
                    active_export_ids: vec!["job".into()],
                },
                w,
                cx,
            )
        });
        w.render_frame(cx);
        w.click("close-cancel", cx);
        assert!(!w.has_active_dialog(cx));
        assert!(!v.read(cx).closing)
    })
    .unwrap();
}
#[gpui_kit::test]
async fn filtered_transcript_copies_only_matching_lines(cx: &mut TestAppContext) {
    let (_dir, w, v) = open(cx).await;
    let detail = serde_json::from_value(serde_json::json!({
        "id": "one", "title": "テスト", "status": "completed", "startedAt": "2025-01-01T00:00:00Z",
        "durationMs": 2000, "inputKind": "file", "inputName": "test.wav", "detectedLanguages": ["ja"],
        "model": {"repoId": "repo"}, "rowVersion": "1", "segmentCount": 2, "recognizedSegmentCount": 2,
        "characterCount": 5, "resumeMode": "none", "segments": [
            {"index":0,"startMs":0,"endMs":1000,"splitReason":"silence","language":"ja","text":"日本語"},
            {"index":1,"startMs":1000,"endMs":2000,"splitReason":"endOfInput","language":"ja","text":"英語"}
        ]
    })).unwrap();
    v.update(cx, |s, cx| {
        s.sessions.merge_detail(detail).unwrap();
        s.selected = vec!["one".into()];
        cx.notify()
    });
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        w.click("copy-transcript", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
            Some("日本語\n英語")
        );
        w.click("transcript-search", cx);
        w.input("日本", cx);
        w.click("copy-transcript", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
            Some("日本語")
        );
    })
    .unwrap();
}
#[gpui_kit::test]
async fn force_close_dialog_can_be_canceled(cx: &mut TestAppContext) {
    use reco_core::api_types::{AppError, AppErrorCode, AppEvent};
    let (_dir, w, v) = open(cx).await;
    cx.update_window(w, |_, w, cx| {
        v.update(cx, |s, cx| {
            s.ingest(
                AppEvent::CloseForceRequired {
                    sequence: "1".into(),
                    active_session_id: Some("session-1".into()),
                    error: AppError {
                        code: AppErrorCode::Internal,
                        message: "停止タイムアウト".into(),
                        recoverable: false,
                    },
                },
                w,
                cx,
            )
        });
        w.render_frame(cx);
        assert!(w.has_active_dialog(cx));
        w.click("close-cancel", cx);
        assert!(!w.has_active_dialog(cx));
        assert!(!v.read(cx).closing);
    })
    .unwrap();
}
#[gpui_kit::test]
async fn long_transcript_wraps_inside_the_reading_column(cx: &mut TestAppContext) {
    let (_dir, w, v) = open(cx).await;
    let long = "これは折り返しを確認するための非常に長い日本語の文字起こし本文です。".repeat(6);
    let detail = serde_json::from_value(serde_json::json!({
        "id": "one", "title": "長文のテスト", "status": "completed", "startedAt": "2025-01-01T00:00:00Z",
        "durationMs": 2000, "inputKind": "file", "inputName": "test.wav", "detectedLanguages": ["ja"],
        "model": {"repoId": "repo"}, "rowVersion": "1", "segmentCount": 1, "recognizedSegmentCount": 1,
        "characterCount": 300, "resumeMode": "none", "segments": [
            {"index":0,"startMs":0,"endMs":2000,"splitReason":"silence","language":"ja","text":long}
        ]
    }))
    .unwrap();
    v.update(cx, |s, cx| {
        s.sessions.merge_detail(detail).unwrap();
        s.selected = vec!["one".into()];
        cx.notify()
    });
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        let viewport = w.find("segments").bounds();
        let row = w.find(("segment", 0usize)).bounds();
        let text = w.find(("segment-text", 0usize)).bounds();
        let copy = w.find(("copy-line", 0usize)).bounds();
        assert!(
            row.origin.x + row.size.width <= viewport.origin.x + viewport.size.width + px(1.),
            "the transcript row must not overflow its scroll container"
        );
        assert!(
            text.size.width > px(200.) && text.size.width < row.size.width,
            "the body must take the available width instead of its full unwrapped text width"
        );
        assert!(
            copy.origin.x + copy.size.width <= viewport.origin.x + viewport.size.width + px(1.),
            "the per-line copy button must stay inside the reading column"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
async fn session_progress_only_redraws_when_the_shown_percentage_changes(cx: &mut TestAppContext) {
    use reco_core::api_types::{AppError, AppErrorCode, AppEvent};
    let (_dir, w, view) = open(cx).await;
    let progress = |sequence: &str, processed_audio_ms: f64| AppEvent::SessionProgress {
        sequence: sequence.into(),
        session_id: "session-1".into(),
        run_id: "run-1".into(),
        processed_audio_ms,
        total_audio_ms: Some(1000.0),
        queued_segments: 0,
    };
    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| s.ingest_batch(&[progress("1", 100.0)], w, cx))
        })
        .unwrap();
    assert!(
        redraw,
        "the first progress moves the transcript from 0% to 10%"
    );
    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| s.ingest_batch(&[progress("2", 104.0)], w, cx))
        })
        .unwrap();
    assert!(!redraw, "10.0% and 10.4% both render as 10%");
    cx.update(|cx| {
        let s = view.read(cx);
        assert_eq!(s.sessions.progress("session-1"), Some(0.104));
        assert_eq!(s.progress_percent("session-1"), 10);
    });
    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| {
                s.ingest_batch(&[progress("3", 106.0), progress("4", 109.0)], w, cx)
            })
        })
        .unwrap();
    assert!(!redraw, "a drained batch that stays at 10% paints nothing");
    cx.update(|cx| {
        assert_eq!(view.read(cx).sessions.progress("session-1"), Some(0.109));
    });

    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| s.ingest_batch(&[progress("5", 120.0)], w, cx))
        })
        .unwrap();
    assert!(redraw, "12% must repaint the transcript progress");

    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| s.ingest_batch(&[progress("6", 999.9)], w, cx))
        })
        .unwrap();
    assert!(redraw, "99.9% is the first event to render as 99%");
    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| s.ingest_batch(&[progress("7", 1000.0)], w, cx))
        })
        .unwrap();
    assert!(!redraw, "the rendered percentage is clamped at 99%");
    cx.update(|cx| assert_eq!(view.read(cx).sessions.progress("session-1"), Some(1.0)));

    let redraw = cx
        .update_window(w, |_, w, cx| {
            view.update(cx, |s, cx| {
                s.ingest_batch(
                    &[AppEvent::NotificationError {
                        sequence: "8".into(),
                        error: AppError {
                            code: AppErrorCode::Internal,
                            message: "boom".into(),
                            recoverable: false,
                        },
                    }],
                    w,
                    cx,
                )
            })
        })
        .unwrap();
    assert!(redraw, "a non-progress event still repaints the window");
}

#[gpui_kit::test]
async fn history_search_updates_the_query_immediately_and_debounces_the_run(
    cx: &mut TestAppContext,
) {
    let (_dir, w, view) = open(cx).await;
    let generation = cx.update(|cx| view.read(cx).generation);
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        w.click("history-search", cx);
        w.input("会議", cx);
    })
    .unwrap();
    cx.update(|cx| {
        let s = view.read(cx);
        assert_eq!(s.query.query.as_deref(), Some("会議"));
        assert!(
            s.search_debounce.is_some(),
            "the query run must be debounced"
        );
        assert_eq!(
            s.generation, generation,
            "the database must not be queried before the debounce elapses"
        );
    });
    cx.wait_for(w, Duration::from_secs(5), |_, cx| {
        view.read(cx).generation > generation
    })
    .await;
}

#[gpui_kit::test]
async fn clearing_the_history_search_runs_the_query_immediately(cx: &mut TestAppContext) {
    let (_dir, w, view) = open(cx).await;
    let generation = cx.update(|cx| view.read(cx).generation);
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        w.click("history-search", cx);
        w.input("会議", cx);
    })
    .unwrap();
    assert_eq!(cx.update(|cx| view.read(cx).generation), generation);
    cx.update_window(w, |_, w, cx| {
        w.press("backspace", cx);
        w.press("backspace", cx);
    })
    .unwrap();
    cx.update(|cx| {
        let s = view.read(cx);
        assert_eq!(s.query.query, None);
        assert!(
            s.search_debounce.is_none(),
            "the pending debounce is canceled"
        );
        assert!(
            s.generation > generation,
            "clearing the search queries the unfiltered history immediately"
        );
    });
}

/// Opens a window showing one completed session with `count` transcript segments.
async fn open_transcript(
    cx: &mut TestAppContext,
    count: u32,
) -> (tempfile::TempDir, AnyWindowHandle, Entity<Desktop>) {
    let (dir, w, v) = open(cx).await;
    let segments = (0..count)
        .map(|i| {
            serde_json::json!({
                "index": i, "startMs": i * 1000, "endMs": (i + 1) * 1000,
                "splitReason": "silence", "language": "ja", "text": format!("発言 {i} の本文"),
            })
        })
        .collect::<Vec<_>>();
    let detail = serde_json::from_value(serde_json::json!({
        "id": "one", "title": "文字起こし", "status": "completed",
        "startedAt": "2025-01-01T00:00:00Z", "durationMs": f64::from(count) * 1000.,
        "inputKind": "file", "inputName": "test.wav", "detectedLanguages": ["ja"],
        "model": {"repoId": "repo"}, "rowVersion": "1", "segmentCount": count,
        "recognizedSegmentCount": count, "characterCount": count * 100,
        "resumeMode": "none", "segments": segments,
    }))
    .unwrap();
    v.update(cx, |s, cx| {
        s.sessions.merge_detail(detail).unwrap();
        s.selected = vec!["one".into()];
        cx.notify()
    });
    (dir, w, v)
}

#[gpui_kit::test]
async fn long_transcripts_render_only_the_visible_segments(cx: &mut TestAppContext) {
    let (_dir, w, _v) = open_transcript(cx, 600).await;
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        // The list starts at the first segment and only builds the rows around the viewport.
        assert!(w.find(("segment", 0usize)).bounds().size.width > px(0.));
        assert!(
            w.try_find(("segment", 599usize)).is_none(),
            "segments far below the viewport must not be shaped"
        );
        // Scrolling moves the rendered rows along with the viewport.
        w.scroll(
            "segments",
            ScrollDelta::Pixels(point(px(0.), px(-600.))),
            cx,
        );
        assert!(
            w.try_find(("segment", 0usize)).is_none(),
            "the first segment scrolls out of the built rows"
        );
        // Search filtering reuses the same list for the matching rows only.
        w.click("transcript-search", cx);
        w.input("発言 300 ", cx);
        w.render_frame(cx);
        w.find(("segment", 300usize)).bounds();
        assert!(
            w.try_find(("segment", 0usize)).is_none(),
            "filtered-out segments are dropped from the list"
        );
    })
    .unwrap();
}
#[gpui_kit::test]
async fn live_segments_follow_a_reader_at_the_end(cx: &mut TestAppContext) {
    let (_dir, w, v) = open_transcript(cx, 40).await;
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        assert!(
            !v.read(cx).transcript_list.at_bottom(),
            "a transcript opens at its first line"
        );
        for _ in 0..40 {
            w.scroll(
                "segments",
                ScrollDelta::Pixels(point(px(0.), px(-240.))),
                cx,
            );
        }
        assert!(
            v.read(cx).transcript_list.at_bottom(),
            "scrolling to the end resumes following"
        );
        commit_segment(w, cx, v, 40);
        w.render_frame(cx);
        assert!(
            w.try_find(("segment", 40usize)).is_some(),
            "the committed segment stays in view"
        );
    })
    .unwrap();
}
#[gpui_kit::test]
async fn live_segments_leave_a_reader_scrolled_away_in_place(cx: &mut TestAppContext) {
    let (_dir, w, v) = open_transcript(cx, 40).await;
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        commit_segment(w, cx, v, 40);
        w.render_frame(cx);
        assert!(
            w.try_find(("segment", 40usize)).is_none(),
            "a reader who scrolled away is not pulled back to the newest segment"
        );
        w.find(("segment", 0usize)).bounds();
    })
    .unwrap();
}
#[gpui_kit::test]
async fn transcript_scrollbar_covers_full_viewport_and_all_segments(cx: &mut TestAppContext) {
    let (_dir, w, v) = open_transcript(cx, 600).await;
    cx.update_window(w, |_, w, cx| {
        w.render_frame(cx);
        w.render_frame(cx);
        let viewport = w.find("segments").bounds();
        let state = v.read(cx).transcript_list.state();
        assert_eq!(
            state.item_count(),
            600,
            "repeated frames must not duplicate rows inside ListState"
        );
        let list_bounds = state.viewport_bounds();
        assert!(
            (list_bounds.size.width - viewport.size.width).abs() <= px(1.),
            "the virtualized list must fill the scroll pane width so the scrollbar aligns"
        );
        let max_offset = state.max_offset_for_scrollbar().y;
        assert!(
            max_offset > px(20_000.),
            "unmeasured rows must contribute to scrollbar height from the first frame, got {max_offset:?}"
        );
        state.set_offset_from_scrollbar(point(px(0.), -max_offset));
        w.render_frame(cx);
        assert!(
            w.try_find(("segment", 599usize)).is_some(),
            "dragging the scrollbar to the bottom must reach the last segment"
        );
    })
    .unwrap();
}

/// Applies the live event a running session emits for its next segment.
fn commit_segment(w: &mut Window, cx: &mut App, view: Entity<Desktop>, index: u32) {
    use reco_core::api_types::{AppEvent, SplitReason, TranscriptSegment};
    let next = index + 1;
    view.update(cx, |s, cx| {
        s.apply(
            AppEvent::SegmentCommitted {
                sequence: next.to_string(),
                session_id: "one".into(),
                row_version: next.to_string(),
                segment_count: next,
                recognized_segment_count: next,
                character_count: next * 100,
                duration_ms: f64::from(next) * 1000.,
                segment: TranscriptSegment {
                    index,
                    start_ms: f64::from(index) * 1000.,
                    end_ms: f64::from(next) * 1000.,
                    split_reason: SplitReason::Silence,
                    language: "ja".into(),
                    text: "追加の発言".into(),
                },
            },
            w,
            cx,
        )
        .unwrap();
        cx.notify()
    });
}
