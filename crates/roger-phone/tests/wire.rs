use roger_core::{Color, PaintCommand, PaintList, Rect, Size};
use roger_phone::wire::{ClientMessage, Frame, PaintPatch, ServerMessage, Status};

fn list(xs: &[f32]) -> PaintList {
    PaintList {
        commands: xs
            .iter()
            .map(|x| PaintCommand::PushClip {
                bounds: Rect::new(*x, 0.0, 1.0, 1.0),
            })
            .collect(),
    }
}

#[test]
fn a_patched_frame_survives_the_wire() {
    let steps: [&[f32]; 5] = [&[1.0, 2.0, 3.0], &[1.0, 9.0, 3.0], &[1.0, 1.0, 1.0], &[1.0, 1.0], &[]];
    let mut shown = PaintList::default();
    let mut before = PaintList::default();
    for (seq, step) in (0..).zip(steps) {
        let after = list(step);
        let sent = ServerMessage::Frame(Box::new(Frame {
            seq,
            background: Color::BLACK,
            paint: PaintPatch::between(&before, &after),
            surfaces: Vec::new(),
            caret: None,
            text_fields: Vec::new(),
            status: Status::default(),
        }));
        let got = ServerMessage::decode(&sent.encode().unwrap()).unwrap();
        assert_eq!(got, sent);
        let ServerMessage::Frame(frame) = got else {
            unreachable!()
        };
        frame.paint.apply(&mut shown).unwrap();
        assert_eq!(shown, after);
        before = after;
    }
}

#[test]
fn a_patch_for_another_frame_is_refused() {
    let patch = PaintPatch {
        keep_head: 2,
        keep_tail: 1,
        commands: Vec::new(),
    };
    assert!(patch.apply(&mut list(&[1.0, 2.0])).is_err());
}

#[test]
fn client_messages_round_trip_and_junk_is_refused() {
    let hello = ClientMessage::Hello {
        version: 1,
        viewport: Size::new(390.0, 844.0),
    };
    assert_eq!(ClientMessage::decode(&hello.encode().unwrap()).unwrap(), hello);
    assert!(ClientMessage::decode(&[250, 1, 2]).is_err());
}
