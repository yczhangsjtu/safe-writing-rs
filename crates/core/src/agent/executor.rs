use crate::agent::parser::ParsedToolCall;
use crate::copilot::CopilotSettings;
use crate::data_structures::PlainText;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub success: bool,
    pub output: String,
    pub error: Option<String>,
}

fn ok(tool_call: &ParsedToolCall, output: impl Into<String>) -> ToolResult {
    ToolResult {
        tool_call_id: tool_call.id.clone(),
        success: true,
        output: output.into(),
        error: None,
    }
}

fn fail(tool_call: &ParsedToolCall, error: impl Into<String>) -> ToolResult {
    ToolResult {
        tool_call_id: tool_call.id.clone(),
        success: false,
        output: String::new(),
        error: Some(error.into()),
    }
}

fn check_byte_boundary(content: &str, offset: usize, label: &str) -> Result<(), String> {
    if offset > content.len() {
        Err(format!(
            "{} {} out of bounds (content length: {} bytes)",
            label,
            offset,
            content.len()
        ))
    } else if !content.is_char_boundary(offset) {
        Err(format!(
            "{} {} is not a UTF-8 character boundary (content length: {} bytes)",
            label,
            offset,
            content.len()
        ))
    } else {
        Ok(())
    }
}

/// Execute one of the defined agent tools against the plaintext and copilot settings.
/// Byte offsets (`position`, `start`, `end`, `start_offset`) that fall inside a UTF-8
/// code point return a failed `ToolResult` instead of panicking. `update_ai_settings`
/// also persists settings into the `.ai` passage on success.
pub fn execute_tool(
    tool_call: &ParsedToolCall,
    plaintext: &mut PlainText,
    copilot_settings: &mut CopilotSettings,
) -> ToolResult {
    let result = execute_tool_inner(tool_call, plaintext, copilot_settings);
    if result.success && tool_call.tool_name == "update_ai_settings" {
        copilot_settings.save_to_plaintext(plaintext);
    }
    result
}

fn execute_tool_inner(
    tool_call: &ParsedToolCall,
    plaintext: &mut PlainText,
    copilot_settings: &mut CopilotSettings,
) -> ToolResult {
    match tool_call.tool_name.as_str() {
        "read_passage" => {
            let passages = plaintext.passages();
            let passage = if let Some(idx) = tool_call.arguments["passage_index"].as_u64() {
                passages.get(idx as usize)
            } else if let Some(title) = tool_call.arguments["passage_title"].as_str() {
                passages.iter().find(|p| p.title == title)
            } else {
                passages.first()
            };

            match passage {
                Some(p) => {
                    let content = &p.content;
                    let content_len = content.len();
                    let start = tool_call.arguments["start_offset"].as_u64().unwrap_or(0) as usize;
                    if let Err(e) = check_byte_boundary(content, start, "start_offset") {
                        return fail(tool_call, e);
                    }
                    let end = if let Some(len) = tool_call.arguments["length"].as_u64() {
                        let raw_end = start.saturating_add(len as usize).min(content_len);
                        if let Err(e) = check_byte_boundary(content, raw_end, "end") {
                            return fail(tool_call, e);
                        }
                        raw_end
                    } else {
                        content_len
                    };
                    ok(
                        tool_call,
                        serde_json::json!({
                            "title": p.title,
                            "content": content[start..end].to_string(),
                            "total_length": content_len
                        })
                        .to_string(),
                    )
                }
                None => fail(tool_call, "Passage not found"),
            }
        }
        "list_passages" => {
            let list: Vec<serde_json::Value> = plaintext
                .passages()
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    serde_json::json!({
                        "index": i,
                        "title": p.title,
                        "length": p.content.len()
                    })
                })
                .collect();
            ok(tool_call, serde_json::to_string(&list).unwrap_or_default())
        }

        "continue_writing" => {
            let idx = tool_call.arguments["passage_index"].as_u64().unwrap_or(0) as usize;
            let text = tool_call.arguments["text"].as_str().unwrap_or("");

            if idx >= plaintext.passages().len() {
                return fail(tool_call, format!("Invalid passage index: {}", idx));
            }

            let current = plaintext
                .content_of_passage(idx)
                .cloned()
                .unwrap_or_default();
            plaintext.set_content(idx, current + text);
            ok(tool_call, "Text appended")
        }
        "insert_text" => {
            let idx = tool_call.arguments["passage_index"].as_u64().unwrap_or(0) as usize;
            let position = tool_call.arguments["position"].as_u64().unwrap_or(0) as usize;
            let text = tool_call.arguments["text"].as_str().unwrap_or("");

            if idx >= plaintext.passages().len() {
                return fail(tool_call, format!("Invalid passage index: {}", idx));
            }

            let current = plaintext
                .content_of_passage(idx)
                .cloned()
                .unwrap_or_default();
            if let Err(e) = check_byte_boundary(&current, position, "position") {
                return fail(tool_call, e);
            }

            plaintext.set_content(
                idx,
                current[..position].to_string() + text + &current[position..],
            );
            ok(tool_call, "Text inserted")
        }
        "replace_text" => {
            let idx = tool_call.arguments["passage_index"].as_u64().unwrap_or(0) as usize;
            let start = tool_call.arguments["start"].as_u64().unwrap_or(0) as usize;
            let end = tool_call.arguments["end"].as_u64().unwrap_or(0) as usize;
            let new_text = tool_call.arguments["new_text"].as_str().unwrap_or("");

            if idx >= plaintext.passages().len() {
                return fail(tool_call, format!("Invalid passage index: {}", idx));
            }

            let current = plaintext
                .content_of_passage(idx)
                .cloned()
                .unwrap_or_default();
            if start > end {
                return fail(
                    tool_call,
                    format!(
                        "Invalid range: {}-{} (content length: {} bytes)",
                        start,
                        end,
                        current.len()
                    ),
                );
            }
            if let Err(e) = check_byte_boundary(&current, start, "start") {
                return fail(tool_call, e);
            }
            if let Err(e) = check_byte_boundary(&current, end, "end") {
                return fail(tool_call, e);
            }

            plaintext.set_content(
                idx,
                current[..start].to_string() + new_text + &current[end..],
            );
            ok(tool_call, "Text replaced")
        }

        "create_character" => {
            let name = tool_call.arguments["name"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let description = tool_call.arguments["description"]
                .as_str()
                .unwrap_or("")
                .to_string();

            if name.is_empty() {
                return fail(tool_call, "Character name is required");
            }

            let aliases: Vec<String> = tool_call.arguments["aliases"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let traits: Vec<String> = tool_call.arguments["traits"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();

            let character = plaintext.workspace.add_character(name, description);
            if !aliases.is_empty() || !traits.is_empty() {
                let _ = plaintext.workspace.update_character(
                    character.id,
                    None,
                    None,
                    if aliases.is_empty() {
                        None
                    } else {
                        Some(aliases)
                    },
                    if traits.is_empty() {
                        None
                    } else {
                        Some(traits)
                    },
                    None,
                );
            }
            let updated = plaintext
                .workspace
                .get_character(character.id)
                .unwrap_or(&character)
                .clone();
            ok(
                tool_call,
                serde_json::to_string(&updated).unwrap_or_default(),
            )
        }
        "update_character" => {
            let id = tool_call.arguments["character_id"].as_u64().unwrap_or(0) as usize;
            let name = tool_call.arguments["name"].as_str().map(|s| s.to_string());
            let description = tool_call.arguments["description"]
                .as_str()
                .map(|s| s.to_string());
            let aliases = tool_call.arguments["aliases"].as_array().map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            });
            let traits = tool_call.arguments["traits"].as_array().map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            });
            let notes = tool_call.arguments["notes"].as_str().map(|s| s.to_string());

            match plaintext.workspace.update_character(
                id,
                name,
                description,
                aliases,
                traits,
                notes,
            ) {
                Ok(c) => ok(tool_call, serde_json::to_string(&c).unwrap_or_default()),
                Err(e) => fail(tool_call, e),
            }
        }
        "delete_character" => {
            let id = tool_call.arguments["character_id"].as_u64().unwrap_or(0) as usize;
            match plaintext.workspace.remove_character(id) {
                Ok(_) => ok(tool_call, "Character deleted"),
                Err(e) => fail(tool_call, e),
            }
        }
        "list_characters" => {
            let list: Vec<serde_json::Value> = plaintext
                .workspace
                .characters
                .iter()
                .map(|c| {
                    serde_json::json!({
                        "id": c.id,
                        "name": c.name,
                        "description": c.description
                    })
                })
                .collect();
            ok(tool_call, serde_json::to_string(&list).unwrap_or_default())
        }
        "get_character" => {
            let character = if let Some(id) = tool_call.arguments["character_id"].as_u64() {
                plaintext.workspace.get_character(id as usize)
            } else if let Some(name) = tool_call.arguments["character_name"].as_str() {
                plaintext.workspace.find_character_by_name(name)
            } else {
                None
            };

            match character {
                Some(c) => ok(tool_call, serde_json::to_string(c).unwrap_or_default()),
                None => fail(tool_call, "Character not found"),
            }
        }

        "create_relationship" => {
            let char_a = tool_call.arguments["character_a_id"].as_u64().unwrap_or(0) as usize;
            let char_b = tool_call.arguments["character_b_id"].as_u64().unwrap_or(0) as usize;
            let rel_type = tool_call.arguments["relationship_type"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let description = tool_call.arguments["description"]
                .as_str()
                .unwrap_or("")
                .to_string();

            match plaintext
                .workspace
                .add_relationship(char_a, char_b, rel_type, description)
            {
                Ok(r) => ok(tool_call, serde_json::to_string(&r).unwrap_or_default()),
                Err(e) => fail(tool_call, e),
            }
        }
        "update_relationship" => {
            let id = tool_call.arguments["relationship_id"].as_u64().unwrap_or(0) as usize;
            let rel_type = tool_call.arguments["relationship_type"]
                .as_str()
                .map(|s| s.to_string());
            let description = tool_call.arguments["description"]
                .as_str()
                .map(|s| s.to_string());

            match plaintext
                .workspace
                .update_relationship(id, rel_type, description)
            {
                Ok(r) => ok(tool_call, serde_json::to_string(&r).unwrap_or_default()),
                Err(e) => fail(tool_call, e),
            }
        }
        "delete_relationship" => {
            let id = tool_call.arguments["relationship_id"].as_u64().unwrap_or(0) as usize;
            match plaintext.workspace.remove_relationship(id) {
                Ok(_) => ok(tool_call, "Relationship deleted"),
                Err(e) => fail(tool_call, e),
            }
        }
        "list_relationships" => {
            let list: Vec<serde_json::Value> = plaintext
                .workspace
                .relationships
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "id": r.id,
                        "character_a_id": r.character_a_id,
                        "character_b_id": r.character_b_id,
                        "type": r.relationship_type
                    })
                })
                .collect();
            ok(tool_call, serde_json::to_string(&list).unwrap_or_default())
        }
        "query_character_relationships" => {
            let char_id = if let Some(id) = tool_call.arguments["character_id"].as_u64() {
                id as usize
            } else if let Some(name) = tool_call.arguments["character_name"].as_str() {
                match plaintext.workspace.find_character_by_name(name) {
                    Some(c) => c.id,
                    None => {
                        return fail(tool_call, format!("Character '{}' not found", name));
                    }
                }
            } else {
                return fail(tool_call, "No character specified");
            };

            let rels = plaintext.workspace.get_character_relationships(char_id);
            let list: Vec<serde_json::Value> = rels
                .iter()
                .map(|r| {
                    let other_id = if r.character_a_id == char_id {
                        r.character_b_id
                    } else {
                        r.character_a_id
                    };
                    serde_json::json!({
                        "id": r.id,
                        "other_character_id": other_id,
                        "type": r.relationship_type,
                        "description": r.description
                    })
                })
                .collect();
            ok(tool_call, serde_json::to_string(&list).unwrap_or_default())
        }

        "set_kv" => {
            let key = tool_call.arguments["key"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let value = tool_call.arguments["value"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let category = tool_call.arguments["category"]
                .as_str()
                .unwrap_or("general")
                .to_string();
            let notes = tool_call.arguments["notes"]
                .as_str()
                .unwrap_or("")
                .to_string();

            plaintext.workspace.set_kv(key, value, category, notes);
            ok(tool_call, "Key-value set")
        }
        "get_kv" => {
            let key = tool_call.arguments["key"].as_str().unwrap_or("");
            match plaintext.workspace.get_kv(key) {
                Some(e) => ok(tool_call, serde_json::to_string(e).unwrap_or_default()),
                None => fail(tool_call, format!("Key '{}' not found", key)),
            }
        }
        "delete_kv" => {
            let key = tool_call.arguments["key"].as_str().unwrap_or("");
            match plaintext.workspace.delete_kv(key) {
                Some(_) => ok(tool_call, "Key deleted"),
                None => fail(tool_call, format!("Key '{}' not found", key)),
            }
        }
        "list_kv" => {
            let category = tool_call.arguments["category"].as_str();
            let entries = if let Some(cat) = category {
                plaintext.workspace.list_kv_by_category(cat)
            } else {
                plaintext.workspace.key_value_store.iter().collect()
            };

            let list: Vec<serde_json::Value> = entries
                .iter()
                .map(|e| {
                    serde_json::json!({
                        "key": e.key,
                        "value": e.value,
                        "category": e.category
                    })
                })
                .collect();
            ok(tool_call, serde_json::to_string(&list).unwrap_or_default())
        }

        "get_ai_settings" => ok(
            tool_call,
            serde_json::json!({
                "background": copilot_settings.background,
                "settings": copilot_settings.settings,
                "notes": copilot_settings.notes,
                "requirements": copilot_settings.requirements,
                "writing_style": copilot_settings.writing_style
            })
            .to_string(),
        ),
        "update_ai_settings" => {
            if let Some(bg) = tool_call.arguments["background"].as_str() {
                copilot_settings.background = bg.to_string();
            }
            if let Some(s) = tool_call.arguments["settings"].as_str() {
                copilot_settings.settings = s.to_string();
            }
            if let Some(n) = tool_call.arguments["notes"].as_str() {
                copilot_settings.notes = n.to_string();
            }
            if let Some(r) = tool_call.arguments["requirements"].as_str() {
                copilot_settings.requirements = r.to_string();
            }
            if let Some(ws) = tool_call.arguments["writing_style"].as_str() {
                copilot_settings.writing_style = ws.to_string();
            }
            ok(tool_call, "AI settings updated successfully")
        }

        _ => fail(tool_call, format!("Unknown tool: {}", tool_call.tool_name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_structures::Passage;

    fn call(tool_name: &str, arguments: serde_json::Value) -> ParsedToolCall {
        ParsedToolCall {
            id: "call_test_1".to_string(),
            tool_name: tool_name.to_string(),
            arguments,
        }
    }

    fn chinese_plaintext() -> PlainText {
        PlainText::from_passages(vec![Passage::new(
            0,
            "第一章".to_string(),
            "你好世界".to_string(),
        )])
    }

    #[test]
    fn test_insert_text_non_char_boundary_returns_error() {
        let mut pt = chinese_plaintext();
        let mut settings = CopilotSettings::default();
        let res = execute_tool(
            &call(
                "insert_text",
                serde_json::json!({
                    "passage_index": 0,
                    "position": 1,
                    "text": "X"
                }),
            ),
            &mut pt,
            &mut settings,
        );

        assert!(!res.success);
        assert_eq!(res.tool_call_id, "call_test_1");
        let err = res.error.unwrap();
        assert!(err.contains("boundary"), "unexpected error: {}", err);
        assert!(err.contains("12"), "should report byte length: {}", err);
        assert_eq!(pt.content_of_passage(0).unwrap(), "你好世界");
    }

    #[test]
    fn test_replace_text_non_char_boundary_returns_error() {
        let mut pt = chinese_plaintext();
        let mut settings = CopilotSettings::default();
        let res = execute_tool(
            &call(
                "replace_text",
                serde_json::json!({
                    "passage_index": 0,
                    "start": 0,
                    "end": 2,
                    "new_text": "啊"
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(!res.success);
        assert_eq!(pt.content_of_passage(0).unwrap(), "你好世界");

        let res2 = execute_tool(
            &call(
                "replace_text",
                serde_json::json!({
                    "passage_index": 0,
                    "start": 3,
                    "end": 3,
                    "new_text": "啊"
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(res2.success);
        assert_eq!(pt.content_of_passage(0).unwrap(), "你啊好世界");
    }

    #[test]
    fn test_insert_text_boundary_ok_and_out_of_range_no_panic() {
        let mut pt = chinese_plaintext();
        let mut settings = CopilotSettings::default();
        let ok_res = execute_tool(
            &call(
                "insert_text",
                serde_json::json!({
                    "passage_index": 0,
                    "position": 3,
                    "text": "，"
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(ok_res.success);
        assert_eq!(pt.content_of_passage(0).unwrap(), "你，好世界");

        let oor = execute_tool(
            &call(
                "insert_text",
                serde_json::json!({
                    "passage_index": 0,
                    "position": 9999,
                    "text": "x"
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(!oor.success);
    }

    #[test]
    fn test_read_passage_utf8_offsets_and_default_full() {
        let mut pt = chinese_plaintext();
        let mut settings = CopilotSettings::default();
        let full = execute_tool(
            &call("read_passage", serde_json::json!({"passage_index": 0})),
            &mut pt,
            &mut settings,
        );
        assert!(full.success);
        let v: serde_json::Value = serde_json::from_str(&full.output).unwrap();
        assert_eq!(v["content"], "你好世界");

        let mid = execute_tool(
            &call(
                "read_passage",
                serde_json::json!({
                    "passage_index": 0,
                    "start_offset": 2,
                    "length": 3
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(!mid.success);

        let slice = execute_tool(
            &call(
                "read_passage",
                serde_json::json!({
                    "passage_index": 0,
                    "start_offset": 3,
                    "length": 3
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(slice.success);
        let v: serde_json::Value = serde_json::from_str(&slice.output).unwrap();
        assert_eq!(v["content"], "好");
    }

    #[test]
    fn test_ai_settings_tools_sync_dot_ai_passage() {
        let mut pt = PlainText::empty();
        let mut settings = CopilotSettings::default();

        let upd = execute_tool(
            &call(
                "update_ai_settings",
                serde_json::json!({
                    "background": "仙侠世界",
                    "writing_style": "古风"
                }),
            ),
            &mut pt,
            &mut settings,
        );
        assert!(upd.success);
        assert_eq!(settings.background, "仙侠世界");
        let ai_content = pt
            .passages()
            .iter()
            .find(|p| p.title == ".ai")
            .map(|p| p.content.clone());
        assert!(ai_content.is_some());
        assert!(ai_content.unwrap().contains("仙侠世界"));

        let get = execute_tool(
            &call("get_ai_settings", serde_json::json!({})),
            &mut pt,
            &mut settings,
        );
        assert!(get.success);
        assert!(get.output.contains("仙侠世界"));
        assert_eq!(get.tool_call_id, "call_test_1");
    }

    #[test]
    fn test_unknown_tool() {
        let mut pt = PlainText::empty();
        let mut settings = CopilotSettings::default();
        let res = execute_tool(
            &call("nonexistent_tool", serde_json::json!({})),
            &mut pt,
            &mut settings,
        );
        assert!(!res.success);
    }
}
