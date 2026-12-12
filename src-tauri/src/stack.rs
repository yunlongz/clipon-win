use crate::models::{ClipItem, StackEntry, StackOrder, StackState};
use chrono::Utc;
use uuid::Uuid;

pub struct PasteStackManager {
    collect_mode: bool,
    order: StackOrder,
    items: Vec<StackEntry>,
}

impl Default for PasteStackManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PasteStackManager {
    pub fn new() -> Self {
        Self {
            collect_mode: false,
            order: StackOrder::Fifo,
            items: Vec::new(),
        }
    }

    pub fn state(&self) -> StackState {
        StackState {
            collect_mode: self.collect_mode,
            order: self.order,
            items: self.items.clone(),
        }
    }

    pub fn is_collect_mode(&self) -> bool {
        self.collect_mode
    }

    pub fn set_collect_mode(&mut self, enabled: bool) -> StackState {
        self.collect_mode = enabled;
        self.state()
    }

    pub fn set_order(&mut self, order: StackOrder) -> StackState {
        self.order = order;
        self.state()
    }

    pub fn push_clip(&mut self, clip: &ClipItem) -> StackState {
        self.items.push(StackEntry {
            entry_id: Uuid::new_v4().to_string(),
            clip_id: clip.id.clone(),
            kind: clip.kind,
            preview: clip.preview.clone(),
            content: clip.content.clone(),
            added_at: Utc::now().timestamp_millis(),
        });
        self.state()
    }

    pub fn pop_next(&mut self) -> Option<StackEntry> {
        if self.items.is_empty() {
            return None;
        }
        match self.order {
            StackOrder::Fifo => Some(self.items.remove(0)),
            StackOrder::Lifo => self.items.pop(),
        }
    }

    pub fn remove_entry(&mut self, entry_id: &str) -> StackState {
        self.items.retain(|e| e.entry_id != entry_id);
        self.state()
    }

    pub fn clear(&mut self) -> StackState {
        self.items.clear();
        self.state()
    }

    /// Merges all queued items into a single string according to separator mode, optionally clearing the stack.
    pub fn merge_all(&mut self, mode: &str, clear_after: bool) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let ordered: Vec<&StackEntry> = match self.order {
            StackOrder::Fifo => self.items.iter().collect(),
            StackOrder::Lifo => self.items.iter().rev().collect(),
        };

        let merged = match mode {
            "comma" => ordered
                .iter()
                .map(|e| e.content.trim())
                .collect::<Vec<_>>()
                .join(", "),
            "space" => ordered
                .iter()
                .map(|e| e.content.trim())
                .collect::<Vec<_>>()
                .join(" "),
            "bullet" => ordered
                .iter()
                .map(|e| format!("- {}", e.content.trim()))
                .collect::<Vec<_>>()
                .join("\n"),
            "numbered" => ordered
                .iter()
                .enumerate()
                .map(|(i, e)| format!("{}. {}", i + 1, e.content.trim()))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => ordered
                .iter()
                .map(|e| e.content.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        };

        if clear_after {
            self.items.clear();
        }
        Some(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ClipKind;

    fn sample_clip(id: &str, text: &str) -> ClipItem {
        ClipItem {
            id: id.to_string(),
            kind: ClipKind::Text,
            content: text.to_string(),
            preview: text.to_string(),
            html_content: None,
            code_language: None,
            url_domain: None,
            color_info: None,
            image_width: None,
            image_height: None,
            image_size_bytes: None,
            thumbnail_data_url: None,
            files: None,
            source_app: "Code.exe".to_string(),
            source_title: "Editor".to_string(),
            content_hash: id.to_string(),
            char_count: text.len(),
            is_pinned: false,
            copy_count: 1,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn test_fifo_and_lifo_paste_stack() {
        let mut stack = PasteStackManager::new();
        stack.push_clip(&sample_clip("1", "Alpha"));
        stack.push_clip(&sample_clip("2", "Beta"));
        stack.push_clip(&sample_clip("3", "Gamma"));

        assert_eq!(stack.pop_next().unwrap().content, "Alpha");
        stack.set_order(StackOrder::Lifo);
        assert_eq!(stack.pop_next().unwrap().content, "Gamma");
        assert_eq!(stack.pop_next().unwrap().content, "Beta");
        assert!(stack.pop_next().is_none());
    }

    #[test]
    fn test_merge_modes() {
        let mut stack = PasteStackManager::new();
        stack.push_clip(&sample_clip("1", "First"));
        stack.push_clip(&sample_clip("2", "Second"));

        let bullets = stack.merge_all("bullet", false).unwrap();
        assert_eq!(bullets, "- First\n- Second");

        let csv = stack.merge_all("comma", true).unwrap();
        assert_eq!(csv, "First, Second");
        assert!(stack.state().items.is_empty());
    }
}
