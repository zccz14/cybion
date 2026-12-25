use super::tests::{create_test_thread, insert_record, insert_upstream, test_state};
use super::*;

fn insert_manual(connection: &Connection, id: &str, content: &str) {
    connection
        .execute(
            "INSERT INTO manuals(id,name,description,content,parent_id,sort_key,trashed_at)
             VALUES(?,'Manual','Use when working',?,NULL,'01',NULL)",
            params![id, content],
        )
        .unwrap();
}

fn load(connection: &Connection, thread_id: &str, manual_id: &str) {
    connection
        .execute(
            "INSERT INTO thread_manual_loads(thread_id,manual_id,loaded_at) VALUES(?,?,?)",
            params![thread_id, manual_id, now()],
        )
        .unwrap();
}

fn save_default_preset(connection: &Connection, settings: &ThreadSettings) {
    let encoded = serde_json::to_string(settings).unwrap();
    let timestamp = now();
    connection
        .execute(
            "INSERT INTO thread_presets(name,settings,use_when,created_at,updated_at) VALUES(?1,?2,?3,?4,?4)
             ON CONFLICT(name) DO UPDATE SET settings=excluded.settings,use_when=excluded.use_when,updated_at=excluded.updated_at",
            params![DEFAULT_PRESET_NAME, &encoded, DEFAULT_PRESET_USE_WHEN, timestamp],
        )
        .unwrap();
}

/// Update the built-in `default` preset with only the cap chosen.
fn set_user_cap(connection: &Connection, cap: i64) {
    let mut settings = load_default_preset(connection).unwrap();
    settings.max_loaded_manuals = cap;
    save_default_preset(connection, &settings);
}

fn set_thread_cap(connection: &Connection, thread_id: &str, cap: i64) {
    connection
        .execute(
            "UPDATE threads SET max_loaded_manuals=? WHERE id=?",
            params![cap, thread_id],
        )
        .unwrap();
}

/// Update the built-in `default` preset with an initial Manual list.
fn set_user_initial(connection: &Connection, ids: &[&str]) {
    let mut settings = load_default_preset(connection).unwrap();
    settings.initial_manual_ids = ids.iter().map(|id| (*id).to_owned()).collect();
    save_default_preset(connection, &settings);
}

fn identity(user: &User) -> axum::Extension<Caller> {
    axum::Extension(Caller {
        user: user.clone(),
        credential: Credential::Session {
            bearer: String::new(),
        },
    })
}

fn insert_manuals(connection: &Connection, count: i64) -> Vec<String> {
    (0..count)
        .map(|index| {
            let id = format!("00000000-0000-4000-8000-0000000030{index:02}");
            insert_manual(connection, &id, "正文");
            id
        })
        .collect()
}

fn developer_messages(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter(|item| item["role"] == "developer")
        .filter_map(|item| item["content"].as_str().map(str::to_owned))
        .collect()
}

fn start_thread(connection: &Connection, thread_id: &str) {
    insert_record(
        connection,
        thread_id,
        "input",
        json!({ "role": "user", "content": "开工" }),
    );
}

#[tokio::test]
async fn a_loaded_manual_is_delivered_once_as_a_developer_message() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-deliver").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let data_dir = state.data_dir.clone();
    let manual = "77777777-7777-4777-8777-777777777777";
    let (first, repeat, messages) = user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, manual, "正文甲");
        load(connection, &thread_id, manual);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let first = manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let repeat = manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        let compiled = compile_thread_context(connection, &data_dir, &thread_id, tail).unwrap();
        Ok((first, repeat, developer_messages(&compiled.items)))
    })
    .await
    .unwrap();
    assert!(first.is_some());
    assert_eq!(repeat, None, "an unchanged loaded Manual is not repeated");
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("正文甲"), "{}", messages[0]);
    assert!(messages[0].contains(manual));
    assert!(messages[0].contains("is loaded in this Thread"));
    // The copy is the Manual JSON the tool would have answered with.
    assert!(messages[0].contains("\"content\": \"正文甲\""));
    assert!(!messages[0].contains("sort_key"));
}

#[tokio::test]
async fn an_edited_loaded_manual_is_delivered_again_and_the_earlier_copy_stays() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-edit").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let data_dir = state.data_dir.clone();
    let manual = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let (second, messages) = user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, manual, "旧正文");
        load(connection, &thread_id, manual);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let first = manual_loads::append_injections(connection, &thread_id, tail)
            .unwrap()
            .unwrap();
        connection
            .execute("UPDATE manuals SET content='新正文' WHERE id=?", [manual])
            .unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let second = manual_loads::append_injections(connection, &thread_id, tail)
            .unwrap()
            .unwrap();
        assert!(second > first);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let compiled = compile_thread_context(connection, &data_dir, &thread_id, tail).unwrap();
        let stored: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM history_records WHERE thread_id=? AND kind='activity'
                   AND json_extract(payload,'$.type')='manual_loaded'",
                [&thread_id],
                |row| row.get(0),
            )
            .unwrap();
        Ok((second, (developer_messages(&compiled.items), stored)))
    })
    .await
    .unwrap();
    let (messages, stored) = messages;
    assert_eq!(stored, 2, "nothing is rewritten: both versions stay");
    assert_eq!(messages.len(), 2);
    assert!(messages[0].contains("旧正文"));
    assert!(messages[1].contains("新正文"));
    assert!(messages[1].contains("authoritative over any earlier copy"));
    assert!(second > 0);
}

#[tokio::test]
async fn a_checkpoint_makes_the_next_compile_deliver_the_loaded_manual_again() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-checkpoint").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let manual = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let (checkpoint, delivered) = user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, manual, "手册正文");
        load(connection, &thread_id, manual);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        let checkpoint = insert_record(
            connection,
            &thread_id,
            "checkpoint",
            json!({ "role": "developer", "content": "# Durable working context" }),
        );
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let delivered = manual_loads::append_injections(connection, &thread_id, tail)
            .unwrap()
            .unwrap();
        Ok((checkpoint, delivered))
    })
    .await
    .unwrap();
    assert!(
        delivered > checkpoint,
        "the copy replaced by the checkpoint is delivered again"
    );
}

#[tokio::test]
async fn unloading_stops_refreshing_and_is_announced_once() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-unload").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let data_dir = state.data_dir.clone();
    let manual = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let (notice, after_edit, messages) = user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, manual, "正文");
        load(connection, &thread_id, manual);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        connection
            .execute(
                "DELETE FROM thread_manual_loads WHERE thread_id=? AND manual_id=?",
                params![thread_id, manual],
            )
            .unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let notice = manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        connection
            .execute("UPDATE manuals SET content='改过' WHERE id=?", [manual])
            .unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let after_edit = manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        let compiled = compile_thread_context(connection, &data_dir, &thread_id, tail).unwrap();
        Ok((notice, after_edit, developer_messages(&compiled.items)))
    })
    .await
    .unwrap();
    assert!(notice.is_some());
    assert_eq!(
        after_edit, None,
        "a released Manual is not refreshed any more"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("is no longer loaded in this Thread"))
    );
    assert!(!messages.iter().any(|message| message.contains("改过")));
}

#[tokio::test]
async fn a_manual_that_stops_resolving_releases_itself() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-missing").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let data_dir = state.data_dir.clone();
    let manual = "ffffffff-ffff-4fff-8fff-ffffffffffff";
    let messages = user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, manual, "正文");
        load(connection, &thread_id, manual);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        manual_loads::append_injections(connection, &thread_id, tail)
            .unwrap()
            .unwrap();
        connection
            .execute(
                "UPDATE manuals SET trashed_at=? WHERE id=?",
                params![now(), manual],
            )
            .unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        assert!(
            manual_loads::append_injections(connection, &thread_id, tail)
                .unwrap()
                .is_some()
        );
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        assert_eq!(
            manual_loads::append_injections(connection, &thread_id, tail).unwrap(),
            None,
            "the release is announced once"
        );
        let loaded = manual_loads::loaded_ids(connection, &thread_id).unwrap();
        assert!(loaded.is_empty(), "a hidden Manual stops being loaded");
        let compiled = compile_thread_context(connection, &data_dir, &thread_id, tail).unwrap();
        Ok(developer_messages(&compiled.items))
    })
    .await
    .unwrap();
    assert!(
        messages
            .iter()
            .any(|message| message.contains("can no longer be read"))
    );
}

#[tokio::test]
async fn the_tools_bind_and_release_a_thread() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-tools").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let manual = "12121212-1212-4212-8212-121212121212";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, manual, "正文");
        Ok(())
    })
    .await
    .unwrap();
    let arguments = json!({ "manual_id": manual }).to_string();
    let first = manual_loads::load_tool_output(&state, &user, &thread.id, &arguments)
        .await
        .unwrap();
    assert_eq!(first["loaded"], json!(true));
    assert_eq!(first["already_loaded"], json!(false));
    assert!(first["note"].as_str().unwrap().contains("controller"));
    let again = manual_loads::load_tool_output(&state, &user, &thread.id, &arguments)
        .await
        .unwrap();
    assert_eq!(
        again["already_loaded"],
        json!(true),
        "loading twice binds once"
    );
    let thread_id = thread.id.clone();
    let bound = user_db(&state, &user, true, move |connection| {
        manual_loads::loaded_ids(connection, &thread_id)
    })
    .await
    .unwrap();
    assert_eq!(bound, vec![manual.to_owned()]);
    let released = manual_loads::unload_tool_output(&state, &user, &thread.id, &arguments)
        .await
        .unwrap();
    assert_eq!(released["unloaded"], json!(true));
    let missing = manual_loads::unload_tool_output(&state, &user, &thread.id, &arguments)
        .await
        .unwrap();
    assert_eq!(missing["unloaded"], json!(false));
    let unknown = manual_loads::load_tool_output(
        &state,
        &user,
        &thread.id,
        &json!({ "manual_id": "00000000-0000-4000-8000-000000000000" }).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(unknown["error"], json!("manual not found"));
}

#[tokio::test]
async fn the_loaded_set_is_capped() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-cap").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let manual = "13131313-1313-4313-8313-131313131313";
    let thread_id = thread.id.clone();
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, manual, "正文");
        for index in 0..manual_loads::DEFAULT_MAX_LOADED_MANUALS {
            let id = format!("00000000-0000-4000-8000-0000000020{index:02}");
            insert_manual(connection, &id, "正文");
            load(connection, &thread_id, &id);
        }
        Ok(())
    })
    .await
    .unwrap();
    let refused = manual_loads::load_tool_output(
        &state,
        &user,
        &thread.id,
        &json!({ "manual_id": manual }).to_string(),
    )
    .await
    .unwrap();
    assert!(
        refused["error"].as_str().unwrap().contains("unload_manual"),
        "{refused}"
    );
    // Twelve is the built-in cap a Thread with no setting of its own inherits.
    assert_eq!(manual_loads::DEFAULT_MAX_LOADED_MANUALS, 12);
    assert!(
        refused["error"].as_str().unwrap().contains("its cap is 12"),
        "{refused}"
    );
}

#[tokio::test]
async fn the_default_preset_cap_is_copied_into_new_threads() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-user-cap").unwrap();
    user_db(&state, &user, true, move |connection| {
        set_user_cap(connection, 2);
        Ok(())
    })
    .await
    .unwrap();
    let thread = create_test_thread(&state, &user).await;
    assert_eq!(thread.max_loaded_manuals, 2);
    let thread_id = thread.id.clone();
    let extra = "15151515-1515-4515-8515-151515151515";
    user_db(&state, &user, true, move |connection| {
        for id in insert_manuals(connection, 2) {
            load(connection, &thread_id, &id);
        }
        insert_manual(connection, extra, "正文");
        assert_eq!(manual_loads::loaded_manual_cap(connection, &thread_id)?, 2);
        Ok(())
    })
    .await
    .unwrap();
    let refused = manual_loads::load_tool_output(
        &state,
        &user,
        &thread.id,
        &json!({ "manual_id": extra }).to_string(),
    )
    .await
    .unwrap();
    assert!(
        refused["error"].as_str().unwrap().contains("its cap is 2"),
        "{refused}"
    );
}

#[tokio::test]
async fn a_thread_cap_is_independent_of_later_default_preset_edits() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-thread-cap").unwrap();
    user_db(&state, &user, true, move |connection| {
        set_user_cap(connection, 1);
        Ok(())
    })
    .await
    .unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let extra = "17171717-1717-4717-8717-171717171717";
    user_db(&state, &user, true, move |connection| {
        // Raising the default preset later does not mutate the existing Thread.
        set_user_cap(connection, 3);
        let ids = insert_manuals(connection, 2);
        load(connection, &thread_id, &ids[0]);
        insert_manual(connection, extra, "正文");
        assert_eq!(manual_loads::loaded_manual_cap(connection, &thread_id)?, 1);
        Ok(())
    })
    .await
    .unwrap();
    let refused = manual_loads::load_tool_output(
        &state,
        &user,
        &thread.id,
        &json!({ "manual_id": extra }).to_string(),
    )
    .await
    .unwrap();
    assert!(
        refused["error"].as_str().unwrap().contains("its cap is 1"),
        "{refused}"
    );
    // Raising this Thread's own cap opens room for one more.
    let thread_id = thread.id.clone();
    user_db(&state, &user, true, move |connection| {
        set_thread_cap(connection, &thread_id, 3);
        Ok(())
    })
    .await
    .unwrap();
    let loaded = manual_loads::load_tool_output(
        &state,
        &user,
        &thread.id,
        &json!({ "manual_id": extra }).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(loaded["loaded"], json!(true), "{loaded}");
}

#[tokio::test]
async fn lowering_the_cap_refuses_the_next_load_and_releases_nothing() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-lower-cap").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let extra = "19191919-1919-4919-8919-191919191919";
    let bound = user_db(&state, &user, true, move |connection| {
        for id in insert_manuals(connection, 3) {
            load(connection, &thread_id, &id);
        }
        insert_manual(connection, extra, "正文");
        set_thread_cap(connection, &thread_id, 2);
        manual_loads::loaded_ids(connection, &thread_id)
    })
    .await
    .unwrap();
    assert_eq!(bound.len(), 3, "a lower cap never unloads anything");
    let refused = manual_loads::load_tool_output(
        &state,
        &user,
        &thread.id,
        &json!({ "manual_id": extra }).to_string(),
    )
    .await
    .unwrap();
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("holds 3 loaded Manuals"), "{refused}");
    assert!(error.contains("its cap is 2"), "{refused}");
    assert!(error.contains("unload_manual"), "{refused}");
}

#[tokio::test]
async fn the_loaded_view_reports_the_bound_manuals() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-view").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let first = "14141414-1414-4414-8414-141414141414";
    let second = "16161616-1616-4616-8616-161616161616";
    user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, first, "正文甲");
        insert_manual(connection, second, "正文乙");
        load(connection, &thread_id, first);
        load(connection, &thread_id, second);
        Ok(())
    })
    .await
    .unwrap();
    let view = loaded_manuals_for(&state, &user, thread.id.clone())
        .await
        .unwrap();
    assert_eq!(view.loaded, vec![first.to_owned(), second.to_owned()]);
    assert_eq!(view.limit, manual_loads::DEFAULT_MAX_LOADED_MANUALS);
    let (head, tail) = (
        view.head.expect("a started Thread has a head"),
        view.tail.unwrap(),
    );
    assert!(
        head <= tail,
        "the range the view reports is the one that replays"
    );
}

#[tokio::test]
async fn the_copy_arrives_right_after_the_load_answer() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loads-order").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    let data_dir = state.data_dir.clone();
    let manual = "15151515-1515-4515-8515-151515151515";
    let (tool_output, copy) = user_db(&state, &user, true, move |connection| {
        start_thread(connection, &thread_id);
        insert_manual(connection, manual, "手册正文");
        insert_record(
            connection,
            &thread_id,
            "response_output",
            json!({
                "type": "function_call",
                "name": "load_manual",
                "arguments": json!({ "manual_id": manual }).to_string(),
                "call_id": "call_load",
            }),
        );
        let answer = insert_record(
            connection,
            &thread_id,
            "tool_output",
            json!({
                "type": "function_call_output",
                "call_id": "call_load",
                "output": json!({ "manual_id": manual, "loaded": true }).to_string(),
            }),
        );
        load(connection, &thread_id, manual);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let compiled = compile_thread_context(connection, &data_dir, &thread_id, tail).unwrap();
        let copy = compiled
            .record_ids
            .iter()
            .zip(compiled.items.iter())
            .filter(|(_, item)| item["role"] == "developer")
            .find(|(_, item)| {
                item["content"]
                    .as_str()
                    .is_some_and(|content| content.contains("is loaded in this Thread"))
            })
            .map(|(id, _)| *id);
        Ok((answer, copy))
    })
    .await
    .unwrap();
    assert!(
        copy.expect("the copy is in the same turn's replay") > tool_output,
        "the copy follows the answer that bound it"
    );
}

/// The User default list is a promise about the start of every new Thread:
/// creation binds it before the first input, so the very first compile carries
/// the copies with no tool call and no turn spent asking for them.
#[tokio::test]
async fn a_new_thread_starts_with_the_users_initial_manuals() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-default").unwrap();
    let first = "10000000-0000-4000-8000-000000000001";
    let second = "10000000-0000-4000-8000-000000000002";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, first, "开局手册甲");
        insert_manual(connection, second, "开局手册乙");
        set_user_initial(connection, &[first, second]);
        Ok(())
    })
    .await
    .unwrap();
    let thread = create_test_thread(&state, &user).await;
    assert_eq!(
        thread.initial_manual_ids,
        vec![first.to_owned(), second.to_owned()],
        "the Thread records the list it was created with"
    );
    let thread_id = thread.id.clone();
    let data_dir = state.data_dir.clone();
    let (loaded, messages) = user_db(&state, &user, true, move |connection| {
        let loaded = manual_loads::loaded_ids(connection, &thread_id).unwrap();
        start_thread(connection, &thread_id);
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        manual_loads::append_injections(connection, &thread_id, tail).unwrap();
        let tail = latest_protocol_record_id(connection, &thread_id).unwrap();
        let compiled = compile_thread_context(connection, &data_dir, &thread_id, tail).unwrap();
        Ok((loaded, developer_messages(&compiled.items)))
    })
    .await
    .unwrap();
    assert_eq!(
        loaded,
        [first, second],
        "the list's order is the order the Thread receives"
    );
    assert_eq!(messages.len(), 2);
    assert!(messages[0].contains("开局手册甲"), "{}", messages[0]);
    assert!(messages[1].contains("开局手册乙"), "{}", messages[1]);
}

/// A Thread created by an integration can name its own list; the account
/// default only fills the Threads that name none.
#[tokio::test]
async fn a_thread_named_list_wins_over_the_user_default() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-explicit").unwrap();
    let default_manual = "20000000-0000-4000-8000-000000000001";
    let named = "20000000-0000-4000-8000-000000000002";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, default_manual, "默认开局");
        insert_manual(connection, named, "指定开局");
        set_user_initial(connection, &[default_manual]);
        Ok(())
    })
    .await
    .unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let thread = create_thread_for(
        &state,
        &user,
        CreateThreadInput {
            search_model: None,
            preset: None,
            budget_usd_nanos: None,
            title: Some("Named".to_owned()),
            external_ref: None,
            model: Some("test-model".to_owned()),
            reasoning_effort: None,
            service_tier_fast: None,
            initial_manual_ids: Some(vec![named.to_owned()]),
            context_budget_tokens: None,
            minimal_mode: None,
            workspace_control: None,
            image_generation_model: None,
            max_loaded_manuals: None,
            audio_transcription_model: None,
        },
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(thread.initial_manual_ids, vec![named.to_owned()]);
    let thread_id = thread.id.clone();
    let loaded = user_db(&state, &user, false, move |connection| {
        manual_loads::loaded_ids(connection, &thread_id)
    })
    .await
    .unwrap();
    assert_eq!(loaded, [named]);
}

/// Every named Manual becomes a binding, so the list has to fit the cap those
/// bindings count against; a longer list is refused where it is written.
#[tokio::test]
async fn an_initial_list_longer_than_the_loaded_manual_cap_is_refused() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-cap").unwrap();
    let error = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath("default".to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: DEFAULT_PRESET_USE_WHEN.to_owned(),
            settings: ThreadSettings {
                search_model: DEFAULT_SEARCH_MODEL.to_owned(),
                budget_usd_nanos: 0,
                model: "gpt-6-astra".to_owned(),
                reasoning_effort: "medium".to_owned(),
                service_tier_fast: false,
                context_budget_tokens: 200_000,
                minimal_mode: false,
                image_generation_model: String::new(),
                max_loaded_manuals: 1,
                initial_manual_ids: vec![
                    "30000000-0000-4000-8000-000000000001".to_owned(),
                    "30000000-0000-4000-8000-000000000002".to_owned(),
                ],
                audio_transcription_model: None,
            },
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
    assert!(
        error.message.contains("at most 1"),
        "the refusal names the cap: {}",
        error.message
    );
}

/// Editing the list on a live Thread keeps the bindings in step: what the list
/// gained is bound, what it lost is released, and a Manual the model loaded on
/// its own keeps its binding.
#[tokio::test]
async fn editing_the_initial_list_binds_what_it_gained_and_releases_what_it_lost() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-edit").unwrap();
    let kept = "40000000-0000-4000-8000-000000000001";
    let dropped = "40000000-0000-4000-8000-000000000002";
    let added = "40000000-0000-4000-8000-000000000003";
    let model_loaded = "40000000-0000-4000-8000-000000000004";
    user_db(&state, &user, true, move |connection| {
        for (id, content) in [
            (kept, "留下"),
            (dropped, "移出"),
            (added, "新加"),
            (model_loaded, "模型自己加载"),
        ] {
            insert_manual(connection, id, content);
        }
        set_user_initial(connection, &[kept, dropped]);
        Ok(())
    })
    .await
    .unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    user_db(&state, &user, true, {
        let thread_id = thread_id.clone();
        move |connection| {
            load(connection, &thread_id, model_loaded);
            Ok(())
        }
    })
    .await
    .unwrap();
    let updated = update_thread(
        State(state.clone()),
        identity(&user),
        AxumPath(thread_id.clone()),
        Json(UpdateThreadInput {
            search_model: None,
            budget_usd_nanos: None,
            title: None,
            model: None,
            reasoning_effort: None,
            service_tier_fast: None,
            context_budget_tokens: None,
            minimal_mode: None,
            workspace_control: None,
            image_generation_model: None,
            max_loaded_manuals: None,
            initial_manual_ids: Some(vec![kept.to_owned(), added.to_owned()]),
            audio_transcription_model: None,
            archived: None,
            unread: None,
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(
        updated.initial_manual_ids,
        vec![kept.to_owned(), added.to_owned()]
    );
    let loaded = user_db(&state, &user, false, move |connection| {
        manual_loads::loaded_ids(connection, &thread_id)
    })
    .await
    .unwrap();
    assert_eq!(
        loaded,
        [kept, model_loaded, added],
        "the released Manual leaves, the gained one arrives, and the model's own binding stays"
    );
}

/// Clearing a Thread's initial list releases the Manuals it had bound.
#[tokio::test]
async fn clearing_the_initial_list_releases_bound_manuals() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-cleared").unwrap();
    let named = "50000000-0000-4000-8000-000000000001";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, named, "线程自己的");
        set_user_initial(connection, &[]);
        Ok(())
    })
    .await
    .unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let thread = create_thread_for(
        &state,
        &user,
        CreateThreadInput {
            search_model: None,
            preset: None,
            budget_usd_nanos: None,
            title: Some("Cleared".to_owned()),
            external_ref: None,
            model: Some("test-model".to_owned()),
            reasoning_effort: None,
            service_tier_fast: None,
            initial_manual_ids: Some(vec![named.to_owned()]),
            context_budget_tokens: None,
            minimal_mode: None,
            workspace_control: None,
            image_generation_model: None,
            max_loaded_manuals: None,
            audio_transcription_model: None,
        },
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let thread_id = thread.id.clone();
    let updated = update_thread(
        State(state.clone()),
        identity(&user),
        AxumPath(thread_id.clone()),
        Json(UpdateThreadInput {
            search_model: None,
            budget_usd_nanos: None,
            title: None,
            model: None,
            reasoning_effort: None,
            service_tier_fast: None,
            context_budget_tokens: None,
            minimal_mode: None,
            workspace_control: None,
            image_generation_model: None,
            max_loaded_manuals: None,
            initial_manual_ids: Some(Vec::new()),
            audio_transcription_model: None,
            archived: None,
            unread: None,
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(updated.initial_manual_ids.is_empty());
    let loaded = user_db(&state, &user, false, move |connection| {
        manual_loads::loaded_ids(connection, &thread_id)
    })
    .await
    .unwrap();
    assert!(loaded.is_empty());
}

/// A Manual hidden by the trash cannot be bound, and one stale id must not stop
/// every new Thread from being created.
#[tokio::test]
async fn a_trashed_manual_in_the_list_is_skipped_instead_of_failing_creation() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-trashed").unwrap();
    let trashed = "60000000-0000-4000-8000-000000000001";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, trashed, "已删除");
        connection
            .execute(
                "UPDATE manuals SET trashed_at=? WHERE id=?",
                params![now(), trashed],
            )
            .unwrap();
        set_user_initial(connection, &[trashed]);
        Ok(())
    })
    .await
    .unwrap();
    let thread = create_test_thread(&state, &user).await;
    assert_eq!(thread.initial_manual_ids, vec![trashed.to_owned()]);
    let thread_id = thread.id.clone();
    let loaded = user_db(&state, &user, false, move |connection| {
        manual_loads::loaded_ids(connection, &thread_id)
    })
    .await
    .unwrap();
    assert!(loaded.is_empty(), "a hidden Manual never becomes a binding");
}

/// The settings picker reads names, not bodies: the same shape the model's
/// `list_manuals` answers with, minus every Manual's content.
#[tokio::test]
async fn the_initial_manual_picker_lists_the_common_root_and_the_users_manuals() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-picker").unwrap();
    let id = "70000000-0000-4000-8000-000000000001";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, id, "正文不该出现在选择器里");
        Ok(())
    })
    .await
    .unwrap();
    let view = list_manual_summaries(State(state.clone()), identity(&user))
        .await
        .unwrap()
        .0;
    let manuals = view["manuals"].as_array().unwrap();
    let common = common_manuals::root_summaries(common_manuals::SOURCE_LANGUAGE);
    assert_eq!(manuals[0]["source"], "common");
    assert_eq!(
        manuals[0]["manual_id"], common[0]["manual_id"],
        "the built-in help manual can be named like any other"
    );
    assert_eq!(manuals[1]["source"], "common");
    assert_eq!(
        manuals[1]["manual_id"], common[1]["manual_id"],
        "the built-in voice manual sits alongside the help manual"
    );
    let local = manuals
        .iter()
        .find(|item| item["manual_id"] == id)
        .expect("the user's Manual is listed");
    assert_eq!(local["source"], "local");
    assert_eq!(local["name"], "Manual");
    assert!(
        local.get("content").is_none(),
        "a picker entry carries no body"
    );
}

/// Initial Manuals are persisted ahead of the Thread's first user input so two
/// Threads created from the same preset with different prompts replay a
/// byte-identical developer prefix before their inputs — hitting the upstream
/// prompt cache — without duplicating deliveries on the first compile.
#[tokio::test]
async fn initial_manuals_precede_the_first_input_so_same_preset_threads_share_a_cache_prefix() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-prefix-cache").unwrap();
    let first = "80000000-0000-4000-8000-000000000001";
    let second = "80000000-0000-4000-8000-000000000002";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, first, "公共前缀手册甲");
        insert_manual(connection, second, "公共前缀手册乙");
        set_user_initial(connection, &[first, second]);
        Ok(())
    })
    .await
    .unwrap();

    let thread_a = create_test_thread(&state, &user).await;
    let thread_b = create_test_thread(&state, &user).await;

    // Before the first input, the Thread remains empty: no history records have
    // been frozen yet, loaded view has no replay range, and Continue is refused.
    assert!(
        history_for(&state, &user, thread_a.id.clone(), 0)
            .await
            .unwrap()
            .is_empty()
    );
    let loaded_before = loaded_manuals_for(&state, &user, thread_a.id.clone())
        .await
        .unwrap();
    assert_eq!(loaded_before.head, None);
    assert_eq!(loaded_before.tail, None);
    assert_eq!(loaded_before.loaded, vec![first, second]);
    let continue_error = user_db(&state, &user, true, {
        let id = thread_a.id.clone();
        let data_dir = state.data_dir.clone();
        move |connection| {
            thread_controls::record_request(
                connection,
                &data_dir,
                &id,
                thread_controls::RequestInput::Continue,
            )
        }
    })
    .await
    .unwrap_err();
    assert_eq!(continue_error.status, StatusCode::CONFLICT);

    let compile_first_turn = |thread_id: String, prompt: &'static str| {
        let state = state.clone();
        let user = user.clone();
        let data_dir = state.data_dir.clone();
        async move {
            user_db(&state, &user, true, move |connection| {
                let (input_id, operation) = thread_controls::record_request(
                    connection,
                    &data_dir,
                    &thread_id,
                    thread_controls::RequestInput::Prompt(json!({
                        "role": "user",
                        "content": prompt,
                    })),
                )?;
                assert_eq!(operation, thread_controls::RequestOperation::Inference);
                let compiled =
                    recovery::current_context(connection, &data_dir, &thread_id, input_id, None)?;
                let manual_loaded_ids: Vec<i64> = connection
                    .prepare(
                        "SELECT id FROM history_records
                         WHERE thread_id=? AND kind='activity'
                           AND json_extract(payload,'$.type')='manual_loaded'
                         ORDER BY id",
                    )?
                    .query_map([&thread_id], |row| row.get(0))?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let window = thread_history_tail(connection, &data_dir, &thread_id)?;
                Ok((input_id, compiled.items, manual_loaded_ids, window))
            })
            .await
            .unwrap()
        }
    };

    let (input_a, items_a, loaded_ids_a, window_a) =
        compile_first_turn(thread_a.id.clone(), "线程甲的独立任务").await;
    let (input_b, items_b, loaded_ids_b, _window_b) =
        compile_first_turn(thread_b.id.clone(), "线程乙的独立任务").await;

    assert_eq!(
        loaded_ids_a.len(),
        2,
        "no duplicate manual_loaded after input"
    );
    assert_eq!(
        loaded_ids_b.len(),
        2,
        "no duplicate manual_loaded after input"
    );
    assert!(
        loaded_ids_a.iter().all(|id| *id < input_a),
        "opening manual_loaded records must precede the first input record"
    );
    assert!(
        loaded_ids_b.iter().all(|id| *id < input_b),
        "opening manual_loaded records must precede the first input record"
    );

    // Replay order: [Manual 1, Manual 2, User Input, Request Tail].
    assert_eq!(items_a[0]["role"], "developer");
    assert!(
        items_a[0]["content"]
            .as_str()
            .unwrap()
            .contains("公共前缀手册甲")
    );
    assert_eq!(items_a[1]["role"], "developer");
    assert!(
        items_a[1]["content"]
            .as_str()
            .unwrap()
            .contains("公共前缀手册乙")
    );
    assert_eq!(items_a[2]["role"], "user");
    assert_eq!(items_a[2]["content"], "线程甲的独立任务");
    assert_eq!(items_b[2]["role"], "user");
    assert_eq!(items_b[2]["content"], "线程乙的独立任务");

    // Byte-identical prefix across Threads created from the same preset.
    assert_eq!(
        serde_json::to_string(&items_a[..2]).unwrap(),
        serde_json::to_string(&items_b[..2]).unwrap(),
        "same-preset Threads must produce a byte-identical prefix before User Input"
    );

    // Opening manual records belong to the first turn in history/window, so a
    // single-turn Thread exposes no spurious load-earlier button.
    assert!(!window_a.has_older);
    assert!(window_a.records.iter().any(|r| r.id == loaded_ids_a[0]));
    assert!(window_a.records.iter().any(|r| r.id == input_a));
}

/// An integration that attaches background context (`POST /api/threads/{id}/context`)
/// before sending the first human message still gets initial Manuals first, so
/// per-ticket context does not bust the preset's shared Manual cache prefix.
#[tokio::test]
async fn initial_manuals_precede_integration_context_and_are_not_duplicated_on_first_input() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-before-context").unwrap();
    let first = "81000000-0000-4000-8000-000000000001";
    let second = "81000000-0000-4000-8000-000000000002";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, first, "集成手册甲");
        insert_manual(connection, second, "集成手册乙");
        set_user_initial(connection, &[first, second]);
        Ok(())
    })
    .await
    .unwrap();

    let thread = create_test_thread(&state, &user).await;
    let ack = thread_context(
        State(state.clone()),
        identity(&user),
        AxumPath(thread.id.clone()),
        Json(ThreadContextInput {
            content: "工单 #42：订单回调延迟".to_owned(),
        }),
    )
    .await
    .unwrap()
    .0;

    let data_dir = state.data_dir.clone();
    let thread_id = thread.id.clone();
    let (items, manual_loaded_count) = user_db(&state, &user, true, move |connection| {
        let (input_id, _) = thread_controls::record_request(
            connection,
            &data_dir,
            &thread_id,
            thread_controls::RequestInput::Prompt(json!({
                "role": "user",
                "content": "请排查原因",
            })),
        )?;
        assert!(ack.record_idx < input_id);
        let compiled =
            recovery::current_context(connection, &data_dir, &thread_id, input_id, None)?;
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE thread_id=? AND kind='activity'
               AND json_extract(payload,'$.type')='manual_loaded'",
            [&thread_id],
            |row| row.get(0),
        )?;
        Ok((compiled.items, count))
    })
    .await
    .unwrap();

    assert_eq!(manual_loaded_count, 2);
    assert_eq!(items[0]["role"], "developer");
    assert!(items[0]["content"].as_str().unwrap().contains("集成手册甲"));
    assert_eq!(items[1]["role"], "developer");
    assert!(items[1]["content"].as_str().unwrap().contains("集成手册乙"));
    assert_eq!(items[2]["role"], "developer");
    assert_eq!(items[2]["content"], "工单 #42：订单回调延迟");
    assert_eq!(items[3]["role"], "user");
    assert_eq!(items[3]["content"], "请排查原因");
}

/// Deferring opening `manual_loaded` persistence until the first protocol record
/// means an idle Thread (e.g. a repair Thread or newly created Thread) whose
/// initial list or Manual content changes before its first input starts with a
/// single fresh prefix and zero stale copies or unload notices.
#[tokio::test]
async fn editing_initial_manuals_or_body_before_first_input_delivers_clean_fresh_prefix() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "initial-edit-before-input").unwrap();
    let kept = "82000000-0000-4000-8000-000000000001";
    let dropped = "82000000-0000-4000-8000-000000000002";
    let added = "82000000-0000-4000-8000-000000000003";
    user_db(&state, &user, true, move |connection| {
        insert_manual(connection, kept, "旧版正文");
        insert_manual(connection, dropped, "将被移除");
        insert_manual(connection, added, "新加入手册");
        set_user_initial(connection, &[kept, dropped]);
        Ok(())
    })
    .await
    .unwrap();

    let thread = create_test_thread(&state, &user).await;
    // Edit the Manual body and change the Thread's initial list before the first input.
    user_db(&state, &user, true, move |connection| {
        connection.execute("UPDATE manuals SET content='新版正文' WHERE id=?", [kept])?;
        Ok(())
    })
    .await
    .unwrap();
    let _ = update_thread(
        State(state.clone()),
        identity(&user),
        AxumPath(thread.id.clone()),
        Json(UpdateThreadInput {
            search_model: None,
            budget_usd_nanos: None,
            title: None,
            model: None,
            reasoning_effort: None,
            service_tier_fast: None,
            context_budget_tokens: None,
            minimal_mode: None,
            workspace_control: None,
            image_generation_model: None,
            max_loaded_manuals: None,
            initial_manual_ids: Some(vec![kept.to_owned(), added.to_owned()]),
            audio_transcription_model: None,
            archived: None,
            unread: None,
        }),
    )
    .await
    .unwrap();

    let data_dir = state.data_dir.clone();
    let thread_id = thread.id.clone();
    let (items, unloaded_count) = user_db(&state, &user, true, move |connection| {
        let (input_id, _) = thread_controls::record_request(
            connection,
            &data_dir,
            &thread_id,
            thread_controls::RequestInput::Prompt(json!({
                "role": "user",
                "content": "开始执行",
            })),
        )?;
        let compiled =
            recovery::current_context(connection, &data_dir, &thread_id, input_id, None)?;
        let unloaded: i64 = connection.query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE thread_id=? AND kind='activity'
               AND json_extract(payload,'$.type')='manual_unloaded'",
            [&thread_id],
            |row| row.get(0),
        )?;
        Ok((compiled.items, unloaded))
    })
    .await
    .unwrap();

    assert_eq!(
        unloaded_count, 0,
        "dropped Manual was never delivered, so no unload notice"
    );
    assert_eq!(items[0]["role"], "developer");
    assert!(items[0]["content"].as_str().unwrap().contains("新版正文"));
    assert!(!items[0]["content"].as_str().unwrap().contains("旧版正文"));
    assert_eq!(items[1]["role"], "developer");
    assert!(items[1]["content"].as_str().unwrap().contains("新加入手册"));
    assert_eq!(items[2]["role"], "user");
    assert_eq!(items[2]["content"], "开始执行");
}
