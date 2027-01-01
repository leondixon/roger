#[derive(Default)]
pub struct ReplyText {
    text: String,
    message_id: Option<String>,
    block_ended: bool,
}

impl ReplyText {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn end_block(&mut self) {
        self.block_ended = true;
    }

    pub fn push(&mut self, chunk: String, message_id: Option<&str>) -> String {
        if chunk.trim().is_empty() {
            self.text.push_str(&chunk);
            return chunk;
        }
        let new_message = match (self.message_id.as_deref(), message_id) {
            (Some(last), Some(next)) => last != next,
            _ => false,
        };
        if let Some(id) = message_id {
            self.message_id = Some(id.to_string());
        }
        let block_ended = std::mem::take(&mut self.block_ended);
        let joined = self.join(chunk, new_message, block_ended);
        self.text.push_str(&joined);
        joined
    }

    fn join(&self, chunk: String, new_message: bool, block_ended: bool) -> String {
        if self.text.trim().is_empty() || self.text.ends_with('\n') || chunk.starts_with('\n') {
            return chunk;
        }
        let in_code = self.text.matches('`').count() % 2 == 1;
        if new_message || (block_ended && !in_code && ends_block(&self.text)) {
            return format!("\n\n{chunk}");
        }
        if in_code || !ends_sentence(&self.text) {
            return chunk;
        }
        let at = self.closing_emphasis(&chunk);
        if !starts_sentence(&chunk[at..]) {
            return chunk;
        }
        format!("{} {}", &chunk[..at], &chunk[at..])
    }

    fn closing_emphasis(&self, chunk: &str) -> usize {
        let length = chunk.len() - chunk.trim_start_matches(['*', '_']).len();
        let marker = &chunk[..length];
        let paragraph = self.text.rsplit("\n\n").next().unwrap_or_default();
        if length > 0 && paragraph.matches(marker).count() % 2 == 1 {
            length
        } else {
            0
        }
    }
}

fn without_closers(text: &str) -> &str {
    text.trim_end_matches(['*', '_', '"', '\'', ')', ']', '”', '’', '`'])
}

fn ends_block(text: &str) -> bool {
    without_closers(text.trim_end()).ends_with(['.', '!', '?', '…', ':'])
}

fn ends_sentence(text: &str) -> bool {
    let sentence = without_closers(text);
    let body = sentence.trim_end_matches(['.', '!', '?', '…']);
    if body.len() == sentence.len() {
        return false;
    }
    let word = body.split_whitespace().next_back().unwrap_or_default();
    let initial = word.chars().count() == 1 && word.chars().all(char::is_uppercase);
    !word.is_empty() && !initial && !word.contains(['.', '/', '\\', ':', '@'])
}

fn starts_sentence(text: &str) -> bool {
    text.trim_start_matches(['*', '_', '"', '\'', '(', '[', '“', '‘'])
        .starts_with(char::is_uppercase)
}
