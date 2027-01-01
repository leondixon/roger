use roger_state::logic::plan::plan_diff::{
    diff_code_block, diff_plan_documents, DiffCodeLine, DiffCodeLineKind, PlanDiffBlock,
    PlanSectionStatus,
};

#[test]
fn fenced_rust_code_block_diffs_line_by_line_preserving_context() {
    let base = "\
## State Schema

```rust
pub struct MatchState {
    pub id: u64,
    pub civ: Civ,
    pub map_seed: u32,
    pub villagers: u32,
    pub tc_hp: u32,
    pub age: u8,
}
```
";
    let updated = "\
## State Schema

```rust
pub struct MatchState {
    pub id: u64,
    pub civ: Civilization,
    pub map_seed: u32,
    pub villagers: u32,
    pub town_center_health: u32,
    pub age: u8,
}
```
";

    let plan_diff = diff_plan_documents(Some(base), updated, Some("Schema"));
    assert_eq!(plan_diff.sections.len(), 1);
    let section = &plan_diff.sections[0];
    assert_eq!(section.status, PlanSectionStatus::Updated);
    assert_eq!(section.blocks.len(), 1);

    let PlanDiffBlock::Modified {
        old_text, new_text, ..
    } = &section.blocks[0]
    else {
        panic!("expected Modified block, got {:?}", section.blocks[0]);
    };

    let code_diff = diff_code_block(old_text, new_text).expect("expected fenced code diff");
    assert_eq!(code_diff.language.as_deref(), Some("rust"));
    assert_eq!(
        code_diff.lines,
        vec![
            DiffCodeLine {
                kind: DiffCodeLineKind::Context,
                text: "pub struct MatchState {".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Context,
                text: "    pub id: u64,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Removed,
                text: "    pub civ: Civ,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Added,
                text: "    pub civ: Civilization,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Context,
                text: "    pub map_seed: u32,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Context,
                text: "    pub villagers: u32,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Removed,
                text: "    pub tc_hp: u32,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Added,
                text: "    pub town_center_health: u32,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Context,
                text: "    pub age: u8,".into(),
            },
            DiffCodeLine {
                kind: DiffCodeLineKind::Context,
                text: "}".into(),
            },
        ]
    );
}

#[test]
fn tilde_fences_and_non_code_blocks_behave_as_expected() {
    let old_tilde = "~~~rust\nlet a = 1;\nlet b = 2;\n~~~";
    let new_tilde = "~~~rust\nlet a = 1;\nlet b = 3;\n~~~";
    let diff = diff_code_block(old_tilde, new_tilde).expect("tilde fenced block should diff");
    assert_eq!(diff.language.as_deref(), Some("rust"));
    assert_eq!(
        diff.lines
            .iter()
            .filter(|l| l.kind == DiffCodeLineKind::Context)
            .count(),
        1
    );
    assert_eq!(
        diff.lines
            .iter()
            .filter(|l| l.kind == DiffCodeLineKind::Removed)
            .count(),
        1
    );
    assert_eq!(
        diff.lines
            .iter()
            .filter(|l| l.kind == DiffCodeLineKind::Added)
            .count(),
        1
    );

    assert!(diff_code_block("plain paragraph", "```rust\nlet x = 1;\n```").is_none());
}
