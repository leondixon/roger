use roger_backend_models::models::Attachment;
use chrono::Utc;
use std::path::Path;
use uuid::Uuid;

pub fn sanitize_attachment_filename(filename: &str) -> Result<&str, String> {
    if filename.is_empty() || filename.len() > 200 {
        return Err("Invalid filename".into());
    }
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err("Invalid filename".into());
    }
    if !filename
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("Invalid filename".into());
    }
    if filename.starts_with('.') {
        return Err("Invalid filename".into());
    }
    Ok(filename)
}

pub async fn write_attachment(
    attachments_dir: &Path,
    name: String,
    mime: String,
    bytes: &[u8],
) -> std::io::Result<Attachment> {
    let ext = name
        .rsplit('.')
        .next()
        .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let id = format!("att-{}", Uuid::new_v4());
    let filename = format!("{id}.{ext}");
    tokio::fs::write(attachments_dir.join(&filename), bytes).await?;
    let is_image = mime.starts_with("image/");
    Ok(Attachment {
        id,
        filename: filename.clone(),
        original_name: name,
        mime,
        size: bytes.len() as u64,
        url: format!("/api/attachments/{filename}"),
        is_image,
        created_at: Utc::now().to_rfc3339(),
    })
}
