use super::*;

fn send(encoder: &mut Encoder, frame: &Buffer, host: &mut Option<Buffer>) -> usize {
    let mut bytes = vec![];
    encoder.send(&mut bytes, &mut frame.clone()).unwrap();
    if !bytes.is_empty() {
        let update = read_frame(&mut &bytes[..], &mut vec![]).unwrap();
        update.apply(host).unwrap();
    }
    assert_eq!(host.as_ref(), Some(frame));
    bytes.len()
}

#[test]
fn unchanged_draw_is_silent_and_one_cell_is_bounded() {
    let mut encoder = Encoder::default();
    let mut host = None;
    let mut frame = Buffer::filled(Rect::new(0, 0, 120, 40), Cell::new("x"));
    let first = send(&mut encoder, &frame, &mut host);
    assert_eq!(send(&mut encoder, &frame, &mut host), 0);
    frame[(7, 9)].set_fg(Color::Blue);
    let delta = send(&mut encoder, &frame, &mut host);
    assert!(delta < 32 && delta * 100 < first);
}

#[test]
fn wide_glyphs_styles_and_erased_cells_round_trip() {
    let mut encoder = Encoder::default();
    let mut host = None;
    let mut frame = Buffer::empty(Rect::new(0, 0, 20, 2));
    frame.set_string(0, 0, "a界b👩‍🚀", Color::Green);
    for (x, color) in COLORS.iter().enumerate() {
        let cell = &mut frame[(x as u16, 1)];
        cell.fg = *color;
        cell.bg = Color::Rgb(45, 99, 231);
        cell.underline_color = Color::Indexed(120);
        cell.modifier = Modifier::BOLD;
    }
    send(&mut encoder, &frame, &mut host);
    frame.set_string(1, 0, "ab界", Color::Yellow);
    frame[(0, 1)].modifier = Modifier::empty();
    send(&mut encoder, &frame, &mut host);
    frame.reset();
    send(&mut encoder, &frame, &mut host);
}

#[test]
fn resize_resets_the_baseline_even_on_return_to_the_same_size() {
    let mut encoder = Encoder::default();
    let mut host = None;
    for width in [4, 1, 4] {
        let frame = Buffer::empty(Rect::new(0, 0, width, 3));
        assert!(send(&mut encoder, &frame, &mut host) > 0);
    }
}

#[test]
fn rejects_partial_oversized_and_out_of_bounds_updates() {
    let mut bytes = vec![];
    Encoder::default()
        .send(
            &mut bytes,
            &mut Buffer::filled(Rect::new(0, 0, 1, 1), Cell::new("x")),
        )
        .unwrap();
    for end in 0..bytes.len() {
        assert!(read_frame(&mut &bytes[..end], &mut vec![]).is_err());
    }
    bytes[9..13].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(read_frame(&mut &bytes[..], &mut vec![]).is_err());
    assert!(read_frame(&mut &u32::MAX.to_le_bytes()[..], &mut vec![]).is_err());
    assert!(area(65535, 65535).is_err());
}

#[test]
fn delta_cannot_be_applied_to_an_unknown_or_wrong_sized_frame() {
    let mut encoder = Encoder::default();
    let mut frame = Buffer::empty(Rect::new(0, 0, 5, 2));
    encoder.send(&mut vec![], &mut frame.clone()).unwrap();
    frame.set_string(0, 0, "x", Color::Reset);
    let mut bytes = vec![];
    encoder.send(&mut bytes, &mut frame).unwrap();
    for mut baseline in [None, Some(Buffer::empty(Rect::new(0, 0, 2, 5)))] {
        let delta = read_frame(&mut &bytes[..], &mut vec![]).unwrap();
        assert!(delta.apply(&mut baseline).is_err());
    }
}
