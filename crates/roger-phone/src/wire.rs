use roger_core::{Color, InputEvent, PaintCommand, PaintList, Rect, Size, WebContent};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

// why: postcard has no field names, so any change to a type below or to `PaintCommand` needs a new version.
pub const WIRE_VERSION: u32 = 1;
pub const VIEW_PATH: &str = "/api/view";
pub const MAX_CLIENT_MESSAGE_BYTES: usize = 1024 * 1024;
const MAX_SERVER_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
const DEFLATE_LEVEL: u8 = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMessage {
    Hello { version: u32, viewport: Size },
    Resize(Size),
    Input(Vec<InputEvent>),
    Painted { seq: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMessage {
    // why: stays first, so a client on any version can still read it.
    Outdated { version: u32 },
    Frame(Box<Frame>),
    Open { url: String },
    Copy { text: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub seq: u64,
    pub background: Color,
    pub paint: PaintPatch,
    pub surfaces: Vec<Surface>,
    pub caret: Option<Rect>,
    // why: phones only raise the keyboard inside the tap itself, before the server can answer it.
    pub text_fields: Vec<Rect>,
    pub status: Status,
}

// why: the page cannot read the painted picture, so it shows this on the canvas for tests and debugging.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub connection: String,
    pub tab: String,
    pub card: String,
    pub notices: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    pub id: String,
    // why: sent once; `None` means the content this id already has.
    pub content: Option<WebContent>,
    pub bounds: Rect,
    pub visible: Rect,
    pub corner_radius: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PaintPatch {
    pub keep_head: usize,
    pub keep_tail: usize,
    pub commands: Vec<PaintCommand>,
}

impl PaintPatch {
    pub fn between(before: &PaintList, after: &PaintList) -> Self {
        let (old, new) = (&before.commands, &after.commands);
        let keep_head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let keep_tail = old[keep_head..]
            .iter()
            .rev()
            .zip(new[keep_head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        Self {
            keep_head,
            keep_tail,
            commands: new[keep_head..new.len() - keep_tail].to_vec(),
        }
    }

    pub fn apply(self, list: &mut PaintList) -> Result<(), WireError> {
        let len = list.commands.len();
        let end = len
            .checked_sub(self.keep_tail)
            .filter(|end| *end >= self.keep_head)
            .ok_or(WireError::Patch)?;
        list.commands.splice(self.keep_head..end, self.commands);
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("the message is not a Roger view message: {0}")]
    Decode(#[from] postcard::Error),
    #[error("the message could not be unpacked")]
    Inflate,
    #[error("the message is too large")]
    TooLarge,
    #[error("the frame does not follow the one before it")]
    Patch,
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WireError> {
    Ok(postcard::from_bytes(bytes)?)
}

impl ClientMessage {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        Ok(postcard::to_allocvec(self)?)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        if bytes.len() > MAX_CLIENT_MESSAGE_BYTES {
            return Err(WireError::TooLarge);
        }
        decode(bytes)
    }
}

impl ServerMessage {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let raw = postcard::to_allocvec(self)?;
        Ok(miniz_oxide::deflate::compress_to_vec(&raw, DEFLATE_LEVEL))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, MAX_SERVER_MESSAGE_BYTES)
            .map_err(|_| WireError::Inflate)?;
        decode(&raw)
    }
}
