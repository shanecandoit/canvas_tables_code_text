//! Opt-in measurements for large workspaces. Run with:
//! cargo test --offline stress_large_table -- --ignored --nocapture

use std::time::{Duration, Instant};

use crate::app::{BlockContent, Msg, TableData};
use crate::cas::BlockKind;
use crate::lua::Start;
use crate::test_support::TempWorkspace;
use crate::workspace::Workspace;

fn measure<T>(name: &str, operation: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let result = operation();
    let elapsed = start.elapsed();
    eprintln!("{name}: {:.2} ms", elapsed.as_secs_f64() * 1000.0);
    (result, elapsed)
}

/// This reports machine-dependent timings without enforcing a flaky default.
/// Set CANVAS_STRESS_BUDGET_MS to fail when any measured phase exceeds it.
#[test]
#[ignore = "opt-in large-table performance measurement"]
fn stress_large_table_commit_edit_snapshot_and_render() {
    let folder = TempWorkspace::new();
    let mut workspace = Workspace::open(folder.path(), Start::Blank).unwrap();
    let table = TableData {
        columns: vec![
            "name".into(),
            "count".into(),
            "price".into(),
            "enabled".into(),
        ],
        rows: (0..10_000)
            .map(|i| {
                vec![
                    format!("item-{i}"),
                    i.to_string(),
                    format!("{}.5", i % 100),
                    "true".into(),
                ]
            })
            .collect(),
    };
    workspace
        .apply(&[Msg::AddBlock(BlockKind::Table), Msg::BeginEdit(1)])
        .unwrap();
    let (_, transfer) = measure("10k draft transfer", || {
        workspace
            .apply(&[Msg::SetDraft {
                id: 1,
                content: BlockContent::Table(table),
            }])
            .unwrap()
    });
    let (_, commit) = measure("10k commit", || {
        workspace.apply(&[Msg::CommitEdit(1)]).unwrap()
    });
    let (snapshot, snapshot_time) = measure("10k snapshot", || workspace.snapshot().unwrap());
    let ctx = egui::Context::default();
    let frame = |snapshot: &crate::app::RenderSnapshot, time| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            time: Some(time),
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            let mut messages = Vec::new();
            crate::view::render(ctx, snapshot, "", &mut messages);
        })
    };
    let _ = frame(&snapshot, 1.0);
    let (output, render) = measure("10k idle canvas render", || frame(&snapshot, 1.1));
    eprintln!("10k visible paint shapes: {}", output.shapes.len());
    assert!(
        output.shapes.len() < 3_000,
        "table rendering should be limited to visible rows"
    );
    workspace
        .apply(&[Msg::SetFlowMode(true), Msg::ToggleFlowPreview(1)])
        .unwrap();
    let notebook = workspace.snapshot().unwrap();
    assert_eq!(notebook.blocks[0].flow.rows, Some(10_000));
    let _ = frame(&notebook, 1.11);
    let (output, flow_render) =
        measure("10k expanded Flow table render", || frame(&notebook, 1.12));
    assert!(
        output.shapes.len() < 3_000,
        "Flow should render only visible table rows"
    );
    workspace.apply(&[Msg::SetFlowMode(false)]).unwrap();
    let (_, begin_edit) = measure("10k begin edit", || {
        workspace.apply(&[Msg::BeginEdit(1)]).unwrap()
    });
    let (_, begin_snapshot) = measure("10k begin-edit snapshot", || workspace.snapshot().unwrap());
    let (editing, edit) = measure("10k cell edit + snapshot", || {
        workspace
            .apply(&[Msg::SetTableCell {
                id: 1,
                row: 9999,
                column: 1,
                value: "12".into(),
            }])
            .unwrap();
        let editing = workspace.snapshot().unwrap();
        let BlockContent::Table(draft) = editing.blocks[0].draft.as_ref().unwrap() else {
            panic!("table draft")
        };
        assert_eq!(draft.rows[9999][1], "12");
        editing
    });
    let _ = frame(&editing, 1.2);
    let (output, edit_render) = measure("10k editing canvas render", || frame(&editing, 1.3));
    assert!(
        output.shapes.len() < 3_000,
        "editing should render only visible rows"
    );
    eprintln!(
        "estimated commit frame: {:.2} ms; edit frame: {:.2} ms",
        (commit + snapshot_time + render).as_secs_f64() * 1000.0,
        (edit + edit_render).as_secs_f64() * 1000.0
    );
    if let Ok(value) = std::env::var("CANVAS_STRESS_BUDGET_MS") {
        let budget = Duration::from_secs_f64(
            value.parse::<f64>().expect("budget must be milliseconds") / 1000.0,
        );
        for (name, duration) in [
            ("draft transfer", transfer),
            ("commit", commit),
            ("snapshot", snapshot_time),
            ("idle render", render),
            ("expanded Flow render", flow_render),
            ("begin edit", begin_edit),
            (
                "begin edit + snapshot + render",
                begin_edit + begin_snapshot + edit_render,
            ),
            ("cell edit + snapshot", edit),
            (
                "commit + snapshot + render",
                commit + snapshot_time + render,
            ),
            ("edit + snapshot + render", edit + edit_render),
        ] {
            assert!(
                duration <= budget,
                "{name} took {duration:?}, over {budget:?}"
            );
        }
    }
}
