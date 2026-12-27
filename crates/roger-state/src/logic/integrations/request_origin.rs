pub fn request_origin_label(chat_id: Option<&str>, launcher_chat_id: Option<&str>) -> &'static str {
    match chat_id {
        None | Some("") => "Roger",
        Some(id) if Some(id) == launcher_chat_id => "Roger",
        Some(id) if id.starts_with("dchat_") => "Question chat",
        Some(id) if id.starts_with("otask_") => "Thread",
        Some(_) => "Chat",
    }
}
