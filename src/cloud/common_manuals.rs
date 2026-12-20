//! Built-in Cybion common manuals (e.g. "Cybion User Help Manual" and
//! "Voice Interaction Manual"): product guidance compiled into the binary as
//! top-level read-only manuals shared by every user.
//!
//! INVARIANT: user-readable common content is compiled in from `common-manuals/`
//! as bilingual (en/zh) copy; the controller never stores, mutates, or
//! synthesizes it at runtime, so every user reads the same forest for a given
//! build and changes ship with releases. Reads select a language: the browser
//! passes its UI language, while model-side tools read the source language.

use super::*;

/// The compiled source language. It backs the model-side reads and any read
/// that carries no explicit language.
pub(super) const SOURCE_LANGUAGE: &str = "zh";

/// Stable UUID of the built-in Voice Interaction Manual (`语音交互手册`).
pub(super) const VOICE_MANUAL_ID: &str = "6a9d7f2c-8b41-4e65-9c3d-1f5a8e2b4d90";

/// `?lang=` on the browser reads: `en` selects the English copy, anything else
/// (including no value) falls back to the source language.
#[derive(Deserialize)]
pub(super) struct LanguageQuery {
    pub(super) lang: Option<String>,
}

pub(super) fn parse_language(value: Option<&str>) -> &'static str {
    match value {
        Some(value) if value.eq_ignore_ascii_case("en") => "en",
        _ => SOURCE_LANGUAGE,
    }
}

/// Bilingual copy: a node carries the same information in every language.
#[derive(Deserialize)]
struct Localized {
    en: String,
    zh: String,
}

impl Localized {
    fn get(&self, language: &str) -> &str {
        if language == "en" { &self.en } else { &self.zh }
    }
}

/// The compiled forest skeleton (`common-manuals/tree.json`); every node's
/// Markdown lives in `common-manuals/<content_file>` and is inlined through
/// `CONTENT`.
#[derive(Deserialize)]
struct CommonForest {
    revision: i64,
    roots: Vec<CommonNode>,
}

#[derive(Deserialize)]
struct CommonNode {
    id: String,
    name: Localized,
    description: Localized,
    content_file: Localized,
    #[serde(default)]
    children: Vec<CommonNode>,
}

static FOREST: LazyLock<CommonForest> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../common-manuals/tree.json"))
        .expect("common-manuals/tree.json is valid JSON")
});

/// `content_file` → Markdown body. `include_str!` needs literal paths, so every
/// file is listed here; a test pins the list against the forest.
const CONTENT: &[(&str, &str)] = &[
    (
        "nodes/en/manual.md",
        include_str!("../../common-manuals/nodes/en/manual.md"),
    ),
    (
        "nodes/zh/manual.md",
        include_str!("../../common-manuals/nodes/zh/manual.md"),
    ),
    (
        "nodes/en/voice.md",
        include_str!("../../common-manuals/nodes/en/voice.md"),
    ),
    (
        "nodes/zh/voice.md",
        include_str!("../../common-manuals/nodes/zh/voice.md"),
    ),
];

fn content(path: &str) -> &'static str {
    CONTENT
        .iter()
        .find(|(candidate, _)| *candidate == path)
        .map(|(_, body)| *body)
        .unwrap_or_default()
}

/// Top-level built-in manuals `list_manuals` lists before the user's own Manuals.
pub(super) fn root_summaries(language: &str) -> Vec<Value> {
    FOREST
        .roots
        .iter()
        .map(|root| {
            json!({
                "manual_id": root.id.as_str(),
                "name": root.name.get(language),
                "description": root.description.get(language),
                "source": "common",
            })
        })
        .collect()
}

/// Reads one common node with its direct children, mirroring a local Manual read.
pub(super) fn read(id: &str, language: &str) -> Option<ManualReadView> {
    let (node, parent_id) = FOREST
        .roots
        .iter()
        .find_map(|root| locate(root, None, id))?;
    Some(ManualReadView {
        manual: ManualView {
            id: node.id.clone(),
            name: node.name.get(language).to_owned(),
            description: node.description.get(language).to_owned(),
            content: content(node.content_file.get(language)).to_owned(),
            parent_id,
            sort_key: String::new(),
            // The compiled forest has no owner to lock it: it is read-only for
            // every Thread by construction.
            locked: false,
            trashed_at: None,
        },
        children: node
            .children
            .iter()
            .map(|child| ManualSummary {
                manual_id: child.id.clone(),
                name: child.name.get(language).to_owned(),
                description: child.description.get(language).to_owned(),
            })
            .collect(),
    })
}

fn locate<'a>(
    node: &'a CommonNode,
    parent_id: Option<String>,
    id: &str,
) -> Option<(&'a CommonNode, Option<String>)> {
    if node.id == id {
        return Some((node, parent_id));
    }
    node.children
        .iter()
        .find_map(|child| locate(child, Some(node.id.clone()), id))
}

/// The whole forest with inlined content, served to the browser at
/// `GET /api/common-manuals?lang=` so users browse exactly what Threads can
/// read, in the language the UI shows.
pub(super) async fn documents(
    axum::Extension(_identity): axum::Extension<Caller>,
    axum::extract::Query(query): axum::extract::Query<LanguageQuery>,
) -> Json<Value> {
    Json(forest_view(parse_language(query.lang.as_deref())))
}

fn forest_view(language: &str) -> Value {
    json!({
        "revision": FOREST.revision,
        "roots": FOREST
            .roots
            .iter()
            .map(|root| node_view(root, language))
            .collect::<Vec<_>>(),
    })
}

fn node_view(node: &CommonNode, language: &str) -> Value {
    json!({
        "id": node.id.as_str(),
        "name": node.name.get(language),
        "description": node.description.get(language),
        "content": content(node.content_file.get(language)),
        "children": node
            .children
            .iter()
            .map(|child| node_view(child, language))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk<'a>(node: &'a CommonNode, visit: &mut impl FnMut(&'a CommonNode)) {
        visit(node);
        for child in &node.children {
            walk(child, visit);
        }
    }

    fn nodes() -> Vec<&'static CommonNode> {
        let mut items = Vec::new();
        for root in &FOREST.roots {
            walk(root, &mut |node| items.push(node));
        }
        items
    }

    #[test]
    fn every_node_has_a_unique_uuid_and_bilingual_copy() {
        assert_eq!(FOREST.roots.len(), 2, "two top-level built-in manuals ship");
        let mut ids = std::collections::BTreeSet::new();
        for node in nodes() {
            Uuid::parse_str(&node.id).expect("common manual ids are UUIDs");
            assert!(ids.insert(node.id.as_str()), "duplicate id {}", node.id);
            for language in ["en", "zh"] {
                assert!(!node.name.get(language).trim().is_empty());
                assert!(!node.description.get(language).trim().is_empty());
                let body = content(node.content_file.get(language));
                assert!(
                    !body.trim().is_empty(),
                    "{} has no compiled {language} content",
                    node.content_file.get(language)
                );
            }
        }
    }

    #[test]
    fn content_list_covers_exactly_the_tree_files() {
        let tree_files: std::collections::BTreeSet<&str> = nodes()
            .iter()
            .flat_map(|node| [node.content_file.en.as_str(), node.content_file.zh.as_str()])
            .collect();
        let listed: std::collections::BTreeSet<&str> =
            CONTENT.iter().map(|(path, _)| *path).collect();
        assert_eq!(tree_files, listed);
    }

    #[test]
    fn read_returns_each_top_level_common_manual() {
        let help = read(&FOREST.roots[0].id, "zh").expect("the help manual reads");
        assert_eq!(help.manual.parent_id, None);
        assert_eq!(help.manual.name, "Cybion 用户帮助手册");
        assert!(help.children.is_empty());
        assert!(!help.manual.content.is_empty());
        assert_eq!(
            read(&FOREST.roots[0].id, "en")
                .expect("the help manual reads in English")
                .manual
                .name,
            "Cybion User Help Manual"
        );

        let voice = read(VOICE_MANUAL_ID, "zh").expect("the voice manual reads");
        assert_eq!(voice.manual.parent_id, None);
        assert_eq!(voice.manual.id, FOREST.roots[1].id);
        assert_eq!(voice.manual.name, "语音交互手册");
        assert!(voice.children.is_empty());
        assert!(voice.manual.content.contains("对讲机模型"));
        let voice_en = read(VOICE_MANUAL_ID, "en").expect("the voice manual reads in English");
        assert_eq!(voice_en.manual.name, "Voice Interaction Manual");
        assert!(voice_en.manual.content.contains("walkie-talkie model"));

        assert!(read("00000000-0000-4000-8000-000000000000", "zh").is_none());
    }

    #[test]
    fn parse_language_falls_back_to_the_source_language() {
        assert_eq!(parse_language(None), "zh");
        assert_eq!(parse_language(Some("en")), "en");
        assert_eq!(parse_language(Some("EN")), "en");
        assert_eq!(parse_language(Some("zh-CN")), "zh");
        assert_eq!(parse_language(Some("fr")), "zh");
    }

    #[test]
    fn root_summaries_list_every_common_manual_in_order() {
        let zh = root_summaries("zh");
        assert_eq!(zh.len(), 2);
        assert_eq!(zh[0]["source"], "common");
        assert_eq!(zh[0]["name"], "Cybion 用户帮助手册");
        assert_eq!(zh[0]["manual_id"], FOREST.roots[0].id.as_str());
        assert_eq!(zh[1]["source"], "common");
        assert_eq!(zh[1]["name"], "语音交互手册");
        assert_eq!(zh[1]["manual_id"], VOICE_MANUAL_ID);

        let en = root_summaries("en");
        assert_eq!(en[0]["name"], "Cybion User Help Manual");
        assert_eq!(en[1]["name"], "Voice Interaction Manual");
    }

    #[test]
    fn forest_view_serves_each_language_with_its_own_copy() {
        let zh = forest_view("zh");
        let en = forest_view("en");
        let zh_roots = zh["roots"].as_array().unwrap();
        let en_roots = en["roots"].as_array().unwrap();
        assert_eq!(zh_roots.len(), 2);
        assert_eq!(en_roots.len(), 2);
        assert_eq!(zh_roots[0]["name"], "Cybion 用户帮助手册");
        assert_eq!(en_roots[0]["name"], "Cybion User Help Manual");
        assert!(
            zh_roots[0]["content"]
                .as_str()
                .unwrap()
                .contains("基本术语")
        );
        assert!(
            en_roots[0]["content"]
                .as_str()
                .unwrap()
                .contains("Basic terms")
        );
        assert_eq!(zh_roots[1]["name"], "语音交互手册");
        assert_eq!(en_roots[1]["name"], "Voice Interaction Manual");
        assert!(
            zh_roots[1]["content"]
                .as_str()
                .unwrap()
                .contains("口语化输出规范")
        );
        assert!(
            en_roots[1]["content"]
                .as_str()
                .unwrap()
                .contains("Audio-first spoken formatting")
        );
    }
}
