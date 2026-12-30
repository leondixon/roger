# Plan: a faster test suite that still catches real breakage

Status: draft, waiting for approval. No test or source file has been changed.

## Overview

Cutting unit tests will make the suite a little smaller, but not faster. Most of Roger's "unit tests" are integration tests that live in `src/`, and the trivial ones take almost no time.

| Change | Tests | Lines | Backend run time |
| --- | --- | --- | --- |
| Today, without the merge gate tests | 785 run | | 31.3s |
| List A: remove tests an integration test already covers | 9 | 265 | no measurable change |
| List B: remove trivial tests with no other coverage | 38 | 562 | no measurable change |
| Change the cleanup in one slow terminal test | 0 removed | a few | about 19s (modelled) |

**Recommendation:** remove list A, fix the slow terminal test, and decide on list B.

> Mental model: a test's cost here is the time it spends waiting on processes and timers, not the number of tests.

## Design

### Inventory

"In `src/`" counts tests in source folders. "In `tests/`" counts tests in each crate's `tests/` folder. Counts come from scanning test attributes, so they can differ by one or two from what the runner reports.

| Crate | In `src/` | In `tests/` |
| --- | --- | --- |
| roger-backend | 796 | 4 |
| roger-app | 111 | 280 |
| roger-state | 95 | 29 |
| roger-kit | 65 | 10 |
| roger-views | 59 | 0 |
| roger-runtime | 50 | 0 |
| roger-workspace | 31 | 0 |
| roger-gpu | 26 | 0 |
| roger-db | 26 | 0 |
| roger-integrations | 22 | 0 |
| roger-shell | 20 | 0 |
| roger-text | 8 | 0 |
| roger-protocol | 3 | 0 |
| roger-test | 2 | 58 |
| roger-sync | 2 | 14 |
| roger-tokens | 2 | 0 |
| roger-layout | 0 | 5 |
| **Total** | **1,318** | **400** |

About 590 of the backend's tests in `src/` are async. Most of those start a server, a database, a git repo or a worker.

### Where the time goes

Measured on this 16-core Linux machine, one test binary at a time, using the times the test runner reports.

| Step | Time |
| --- | --- |
| Build the backend program | 35s |
| Then build every test binary | 54s |
| Run `roger-backend`, without the merge gate tests | 31.3s |
| Run every other test binary | about 47s |

- The 154 quickest backend tests take 0.016s together. In a model of the 16-thread run, which reproduces the measured 31.3s, removing all 154 still gives 31.3s.
- The 12 slowest backend tests use 85 of the 266 thread-seconds.
- `worker_terminal_cap_of_eight_and_delete_process_tree_cleanup` takes 17.3s and starts late, so it sets the finish time. It closes eight login shells one after another, at about 2s each.
- The 23 test binaries in `roger-app` take only 1 to 2s each to compile and link, so merging them would save little here.

### List A: remove, already covered

| Domain | Remove | Covered by | What is lost |
| --- | --- | --- | --- |
| Backend command line | `test_top_level_args_parsing` | `version_help_and_unknown_args_exit_before_opening_data_dir` | `-V`, `-h`, `help`, and an extra argument after `--version` |
| Hub service | `renders_hub_unit_with_expected_command` | `hub_cli_init_status_and_install_print_work_end_to_end` | `RestartForceExitStatus=75`; move this check into the covering test |
| Loop runner | `evaluate_iteration_max_iterations_cap` | `self_check_retry_schedules_and_stops_at_cap` | Nothing |
| Standalone chats | `standalone_chat_store_crud_and_ordering` | `standalone_chat_http_seed_snapshot_patch_and_discard` | The order of two chats; add a second chat to the covering test |
| Worker pause and resume | `build_remote_recap_and_pause_resume_prompt_helpers` | `paused_for_load_queues_resumes_ahead_of_new_and_sets_may_pause_and_recap` | The generic prompt used when no command was running |
| Chat storage | `test_chat_and_message_round_trip` | `test_stream_chat_with_context_prefetch_and_persistence` | Nothing |
| Quoting | `quoting_to_the_launcher_leaves_the_full_screen_viewer` | `text_picked_in_the_full_screen_viewer_is_quoted_to_the_thread_or_the_launcher` | Nothing |
| Quoting | `a_quote_into_a_card_note_fills_the_note_of_the_card_on_screen` | `a_passage_of_a_plan_opens_a_side_chat_or_becomes_a_note` | Nothing |
| Orbit | `an_empty_live_app_invents_no_threads_or_repos` | `empty_orbit_renders_roger_with_no_planets` | The check for zero robots |

### List B: trivial, but nothing else covers them

`AGENTS.md` says not to write tests like these. The task says to keep a test when nothing else covers it. **These stay unless you choose to remove them.**

| Domain | Tests |
| --- | --- |
| App, developer reload (6) | `summarises_the_first_compiler_error`, `matches_cargo_profile_args_to_the_running_binary_folder`, `caps_dev_build_jobs_to_keep_ui_headroom`, `maps_linux_build_layout_for_each_profile`, `linux_cross_build_only_runs_on_macos_unless_skipped`, `linux_build_error_summary_keeps_missing_prerequisites_and_install_command` |
| App, window and input (10) | `a_file_that_cannot_be_read_is_explained_without_the_system_error`, `side_buttons_and_swipes_go_back_and_forward`, `titlebar_double_click_respects_interval_and_distance`, `orbit_hover_slowdown_and_wall_clock_beat_tick`, `frame_interval_adapts_to_any_display_hz_and_override`, `the_loop_wakes_for_the_earliest_deadline`, `parses_viewport_size_and_defaults`, `every_command_that_changes_the_ui_is_enabled_in_the_menu`, `each_outcome_has_its_dialog_and_only_offers_lead_somewhere`, `reads_one_line_at_a_time_and_leaves_the_rest` |
| Shell (5) | `describe_picked_file_classifies_video_and_gif_mimes`, `new_dev_capture_path_uses_dev_captures_dir`, `samples_have_the_electron_shape_and_grow_with_work`, `the_status_reads_like_the_electron_one`, `mermaid_travels_inside_the_page_with_its_licence` |
| Drawing and style (5) | `video_encoder_is_send`, `glyph_atlas_shelf_allocator_packs_without_overlap`, `palette_slots_match_alacritty_named_colors`, `work_type_color_handles_unclassified_custom_and_overridden_slots`, `inspector_overlay_declares_100ms_fade_motion` |
| Compute monitor (3) | `parse_nvidia_smi_gpu_info_picks_highest_vram`, `parse_nvidia_smi_single_and_multi_gpu`, `parse_sysfs_gpu_busy_percent_values` |
| Backend helpers (9) | `ansi_stripping_and_localhost_url_detection`, `extract_runnable_strips_comments_and_blanks`, `extract_runnable_returns_none_for_comments_only`, `format_ws_connect_error_formats_common_io_errors`, `missing_build_message_formats_non_linux_target`, `normalize_request_rejects_empty_term_and_truncates_fields`, `parse_define_output_handles_strict_json_fenced_json_and_plain_text`, `session_cache_hits_refresh_lru_and_evict_oldest`, `truncate_output_tail_respects_utf8_boundaries` |

If list B goes, I would still keep the three compute monitor tests. They read real tool output, and wrong numbers there change which worker gets a thread.

### Keep

Everything else stays, by domain:

- **Security and access:** auth, devices, vault, MCP keys and sign-in, sandbox, secret redaction, terminal command checks.
- **Data:** migrations, settings, sync, hub transfer, backups.
- **Threads:** merge gate, merging, worktrees, blockers, sub-threads, queues, autonomy, restart and resume.
- **Routing:** slots, work types, presets, fallback, worker choice, load limits.
- **External formats:** Linear, Slack, ACP, worker protocol, Tailscale output.
- **UI:** headless view, interaction, rendering and accessibility tests.

Some tests look redundant but check something the matching integration test does not, so they stay. Examples:

- `test_pick_linear_state_id_prefers_exact_name_then_lowest_position_type`: matching a status by its exact name.
- `test_acp_entry_builders_and_deduplication`: a user's own server entry is not replaced.
- `test_extract_markdown_image_refs_supports_carousels_and_skips_code_blocks`: images named only in code blocks are not opened.
- `starting_a_thread_moves_the_conversation_into_the_launcher`: text already typed is not lost.
- The three `vt.rs` tests: the web build uses this terminal, and `tests/terminal.rs` does not run it.

## Implementation

Small enough for one thread; no parallel agents. One commit per step.

1. **`roger-backend`, speed:** in the terminal limit test, close the remaining shells at the same time. The checks do not change.
2. **`roger-backend` and `roger-db`, list A:** add the two moved checks first, then remove six tests.
3. **`roger-state` and `roger-views`, list A:** remove three tests.
4. **List B, only if approved:** one commit per crate.

### Assumptions you can veto

- The tables for the 43 work types and three presets stay, because you listed slot and routing rules as critical.
- Tests stay in the files they are in. Moving 590 tests out of `src/` would be a lot of change for no speed gain.
- Four tests that pause a running thread take 5 to 10s each. I have not found the cause, so they are not in this plan's saving.

## Verification

- Run the full checks from `AGENTS.md` after each step, on a machine with `cargo-nextest`.
- Compare the list of test names before and after. Only the approved names may disappear.
- Time `roger-backend` before and after step 1.

## Risks

- **Merge gate tests are unmeasured.** Nine of the ten failed here because `cargo-nextest` is not installed on this machine. They run real builds, so they could be a large part of the time elsewhere.
- **The 19s figure is a model.** It assumes the terminal test drops from 17.3s to about 4.5s.
- **Linux only.** A Mac may show different link times and slow tests.
- **CI does not run UI tests.** It runs the tests of eight backend crates and only compiles the rest. No backend test should be removed because a `roger-app` test covers it; list A does not do this.
- **Depth of review.** I read the code of about 130 candidates. I sorted the rest by name, file and timing, and kept them.
- **Build time barely changes.** Lists A and B are about 830 of roughly 89,000 lines in test modules, under 1%.
