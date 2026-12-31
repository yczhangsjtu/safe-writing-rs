use crate::agent::skills::CustomSkill;
use crate::data_structures::PlainText;

pub const AI_PASSAGE_NAME: &str = ".ai";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    pub display: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Default)]
pub struct CopilotSettings {
    pub background: String,
    pub settings: String,
    pub notes: String,
    pub requirements: String,
    pub writing_style: String,
    pub custom_system_prompt: String,
    pub use_custom_prompt: bool,
    pub custom_skills: Vec<CustomSkill>,
}

pub fn get_default_system_prompt() -> String {
    r#"You are a professional writing assistant. Your role is to help create high-quality content while respecting established context and guidelines.

Follow these principles:
1. Consistency - Maintain established characters, settings, and plot elements
2. Quality - Write engaging, polished prose
3. Respect - Honor the author's vision and preferences
4. Tools - Use available tools proactively to understand context before writing"#.to_string()
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_xml(s: &str) -> String {
    s.replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let start_tag = format!("<{}>", tag);
    let end_tag = format!("</{}>", tag);
    let start = xml.find(&start_tag)? + start_tag.len();
    let end = xml[start..].find(&end_tag)?;
    Some(xml[start..start + end].to_string())
}

fn push_tag(xml: &mut String, indent: &str, tag: &str, value: &str) {
    xml.push_str(&format!(
        "{}<{}>{}</{}>\n",
        indent,
        tag,
        escape_xml(value),
        tag
    ));
}

fn parse_custom_skills(xml: &str) -> Vec<CustomSkill> {
    let Some(container) = extract_tag(xml, "custom_skills") else {
        return Vec::new();
    };
    const ITEM_START: &str = "<custom_skill>";
    const ITEM_END: &str = "</custom_skill>";
    let mut skills = Vec::new();
    let mut rest = container.as_str();
    while let Some(start_idx) = rest.find(ITEM_START) {
        let after_start = &rest[start_idx + ITEM_START.len()..];
        let Some(end_idx) = after_start.find(ITEM_END) else {
            break;
        };
        let block = &after_start[..end_idx];
        skills.push(CustomSkill {
            id: extract_tag(block, "id")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            name: extract_tag(block, "name")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            description: extract_tag(block, "description")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            system_prompt_addition: extract_tag(block, "system_prompt_addition")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            first_message: extract_tag(block, "first_message")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            replaces_builtin: extract_tag(block, "replaces_builtin")
                .filter(|s| !s.is_empty())
                .map(|s| unescape_xml(&s)),
        });
        rest = &after_start[end_idx + ITEM_END.len()..];
    }
    skills
}

impl CopilotSettings {
    pub fn to_xml(&self) -> String {
        let mut xml = String::new();
        xml.push_str("<ai_settings>\n");

        xml.push_str(&format!(
            "  <background>{}</background>\n",
            escape_xml(&self.background)
        ));
        xml.push_str(&format!(
            "  <settings>{}</settings>\n",
            escape_xml(&self.settings)
        ));
        xml.push_str(&format!("  <notes>{}</notes>\n", escape_xml(&self.notes)));
        xml.push_str(&format!(
            "  <requirements>{}</requirements>\n",
            escape_xml(&self.requirements)
        ));
        xml.push_str(&format!(
            "  <writing_style>{}</writing_style>\n",
            escape_xml(&self.writing_style)
        ));
        xml.push_str(&format!(
            "  <use_custom_prompt>{}</use_custom_prompt>\n",
            self.use_custom_prompt
        ));
        xml.push_str(&format!(
            "  <custom_system_prompt>{}</custom_system_prompt>\n",
            escape_xml(&self.custom_system_prompt)
        ));

        xml.push_str("  <custom_skills>\n");
        for skill in &self.custom_skills {
            xml.push_str("    <custom_skill>\n");
            push_tag(&mut xml, "      ", "id", &skill.id);
            push_tag(&mut xml, "      ", "name", &skill.name);
            push_tag(&mut xml, "      ", "description", &skill.description);
            push_tag(
                &mut xml,
                "      ",
                "system_prompt_addition",
                &skill.system_prompt_addition,
            );
            push_tag(&mut xml, "      ", "first_message", &skill.first_message);
            if let Some(replaces) = &skill.replaces_builtin
                && !replaces.is_empty()
            {
                push_tag(&mut xml, "      ", "replaces_builtin", replaces);
            }
            xml.push_str("    </custom_skill>\n");
        }
        xml.push_str("  </custom_skills>\n");

        xml.push_str("</ai_settings>");
        xml
    }

    pub fn from_xml(xml: &str) -> Option<Self> {
        Some(Self {
            background: extract_tag(xml, "background")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            settings: extract_tag(xml, "settings")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            notes: extract_tag(xml, "notes")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            requirements: extract_tag(xml, "requirements")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            writing_style: extract_tag(xml, "writing_style")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            use_custom_prompt: extract_tag(xml, "use_custom_prompt")
                .map(|s| s == "true")
                .unwrap_or(false),
            custom_system_prompt: extract_tag(xml, "custom_system_prompt")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
            custom_skills: parse_custom_skills(xml),
        })
    }

    pub fn load_from_plaintext(plaintext: &PlainText) -> Self {
        for passage in plaintext.passages() {
            if passage.title == AI_PASSAGE_NAME
                && let Some(settings) = Self::from_xml(&passage.content)
            {
                return settings;
            }
        }
        Self::default()
    }

    pub fn save_to_plaintext(&self, plaintext: &mut PlainText) {
        let xml = self.to_xml();
        let ai_passage_index = plaintext
            .passages()
            .iter()
            .position(|p| p.title == AI_PASSAGE_NAME);

        if let Some(index) = ai_passage_index {
            plaintext.set_content(index, xml);
        } else {
            plaintext.insert_new_passage(plaintext.num_passages(), AI_PASSAGE_NAME.to_string());
            plaintext.set_content(plaintext.num_passages() - 1, xml);
        }
    }

    pub fn reset_to_default(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_custom_skills() -> Vec<CustomSkill> {
        vec![
            CustomSkill {
                id: "custom_world".to_string(),
                name: "世界观 <定制> & 设定".to_string(),
                description: "背景 & 规则 <tag>".to_string(),
                system_prompt_addition: "Ask about A & B < C > D".to_string(),
                first_message: "你好 <世界> & welcome".to_string(),
                replaces_builtin: None,
            },
            CustomSkill {
                id: "override_chars".to_string(),
                name: "人物覆写".to_string(),
                description: "Override builtin".to_string(),
                system_prompt_addition: "Custom char prompt".to_string(),
                first_message: "Start chars".to_string(),
                replaces_builtin: Some("define_characters".to_string()),
            },
        ]
    }

    #[test]
    fn test_copilot_settings_default() {
        let settings = CopilotSettings::default();
        assert!(settings.background.is_empty());
        assert!(settings.settings.is_empty());
        assert!(settings.notes.is_empty());
        assert!(settings.requirements.is_empty());
        assert!(settings.writing_style.is_empty());
        assert!(settings.custom_system_prompt.is_empty());
        assert!(!settings.use_custom_prompt);
        assert!(settings.custom_skills.is_empty());
    }

    #[test]
    fn test_copilot_settings_xml_roundtrip() {
        let settings = CopilotSettings {
            background: "Fantasy world".to_string(),
            settings: "Magic system".to_string(),
            notes: "Keep consistent".to_string(),
            requirements: "Write 500 words".to_string(),
            writing_style: "Descriptive".to_string(),
            custom_system_prompt: "Custom prompt".to_string(),
            use_custom_prompt: true,
            custom_skills: Vec::new(),
        };
        let xml = settings.to_xml();
        let parsed = CopilotSettings::from_xml(&xml).unwrap();
        assert_eq!(parsed.background, "Fantasy world");
        assert_eq!(parsed.settings, "Magic system");
        assert_eq!(parsed.notes, "Keep consistent");
        assert_eq!(parsed.requirements, "Write 500 words");
        assert_eq!(parsed.writing_style, "Descriptive");
        assert_eq!(parsed.custom_system_prompt, "Custom prompt");
        assert!(parsed.use_custom_prompt);
        assert_eq!(parsed, settings);
    }

    #[test]
    fn test_custom_skills_xml_roundtrip() {
        let settings = CopilotSettings {
            background: "Background".to_string(),
            custom_skills: sample_custom_skills(),
            ..CopilotSettings::default()
        };
        let xml = settings.to_xml();
        assert!(xml.contains("<custom_skills>"));
        let parsed = CopilotSettings::from_xml(&xml).unwrap();
        assert_eq!(parsed.custom_skills.len(), 2);
        assert_eq!(parsed.custom_skills, settings.custom_skills);
        assert_eq!(parsed, settings);
    }

    #[test]
    fn test_legacy_xml_without_custom_skills_compatible() {
        let legacy_xml = r#"<ai_settings>
  <background>Old world</background>
  <settings>Old rules</settings>
  <notes>Be careful</notes>
  <requirements>Short</requirements>
  <writing_style>Classic</writing_style>
  <use_custom_prompt>true</use_custom_prompt>
  <custom_system_prompt>Legacy &amp; prompt</custom_system_prompt>
</ai_settings>"#;
        let parsed = CopilotSettings::from_xml(legacy_xml).unwrap();
        assert_eq!(parsed.background, "Old world");
        assert_eq!(parsed.settings, "Old rules");
        assert_eq!(parsed.notes, "Be careful");
        assert_eq!(parsed.requirements, "Short");
        assert_eq!(parsed.writing_style, "Classic");
        assert!(parsed.use_custom_prompt);
        assert_eq!(parsed.custom_system_prompt, "Legacy & prompt");
        assert!(parsed.custom_skills.is_empty());
    }

    #[test]
    fn test_save_load_from_plaintext() {
        let mut plaintext = PlainText::empty();
        let settings = CopilotSettings {
            background: "My background".to_string(),
            custom_skills: sample_custom_skills(),
            ..CopilotSettings::default()
        };
        settings.save_to_plaintext(&mut plaintext);
        assert!(
            plaintext
                .passages()
                .iter()
                .any(|p| p.title == AI_PASSAGE_NAME)
        );
        settings.save_to_plaintext(&mut plaintext);
        assert_eq!(
            plaintext
                .passages()
                .iter()
                .filter(|p| p.title == AI_PASSAGE_NAME)
                .count(),
            1
        );

        let loaded = CopilotSettings::load_from_plaintext(&plaintext);
        assert_eq!(loaded, settings);
    }

    #[test]
    fn test_escape_unescape_xml() {
        let original = "Hello <world> & friends";
        let escaped = escape_xml(original);
        assert_eq!(escaped, "Hello &lt;world&gt; &amp; friends");
        let unescaped = unescape_xml(&escaped);
        assert_eq!(unescaped, original);
    }

    #[test]
    fn test_reset_to_default() {
        let mut settings = CopilotSettings {
            background: "Some background".to_string(),
            settings: "Some settings".to_string(),
            notes: "Some notes".to_string(),
            requirements: "Some requirements".to_string(),
            writing_style: "Some style".to_string(),
            custom_system_prompt: "Custom".to_string(),
            use_custom_prompt: true,
            custom_skills: sample_custom_skills(),
        };
        settings.reset_to_default();
        assert!(settings.background.is_empty());
        assert!(!settings.use_custom_prompt);
        assert!(settings.custom_skills.is_empty());
    }
}
