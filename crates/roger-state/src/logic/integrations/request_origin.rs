/// Where a permission or approval request with no thread on its card came from.
pub fn request_origin_label(chat_id: Option<&str>, launcher_chat_id: Option<&str>) -> &'static str {
    match chat_id {
        None | Some("") => "Roger",
        Some(id) if Some(id) == launcher_chat_id => "Roger",
        Some(id) if id.starts_with("dchat_") => "Question chat",
        Some(id) if id.starts_with("otask_") => "Thread",
        Some(_) => "Chat",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(chat_id: Option<&str>) -> &'static str {
        request_origin_label(chat_id, Some("chat-launcher"))
    }

    #[test]
    fn the_launcher_or_no_chat_is_roger() {
        assert_eq!(label(Some("chat-launcher")), "Roger");
        assert_eq!(label(None), "Roger");
    }

    #[test]
    fn a_question_chat_is_named_by_its_session_id() {
        assert_eq!(label(Some("dchat_odec_1__q1")), "Question chat");
    }

    #[test]
    fn unloaded_threads_and_other_chats() {
        assert_eq!(label(Some("otask_gone")), "Thread");
        assert_eq!(label(Some("chat-other")), "Chat");
    }
}
