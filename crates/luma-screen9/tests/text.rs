// SPDX-License-Identifier: GPL-3.0-or-later

use luma_screen9::{FRAME_SIZE, SPACING_Y, Screen, draw_character, draw_string};

const TOP_SIZE: usize = 400 * 240 * 3;

fn frame() -> Box<[u8; FRAME_SIZE]> {
    vec![0; FRAME_SIZE].into_boxed_slice().try_into().unwrap()
}

fn lit(frame: &[u8; FRAME_SIZE]) -> Vec<usize> {
    (0..FRAME_SIZE / 3)
        .filter(|pixel| frame[pixel * 3..][..3] != [0; 3])
        .collect()
}

#[test]
fn pixels_lie_in_columns_from_the_bottom_up() {
    let mut frame = frame();
    draw_character(&mut frame, Screen::Top, 2, 5, 0x11_22_33, b'_');
    let pixels = lit(&frame);
    assert!(!pixels.is_empty());
    for pixel in pixels {
        let (column, row) = (pixel / 240, 239 - pixel % 240);
        assert!((2..10).contains(&column) && (5..13).contains(&row));
        assert_eq!(frame[pixel * 3..][..3], [0x11, 0x22, 0x33]);
    }
}

#[test]
fn text_above_the_bottom_image_lands_in_the_top_one() {
    let mut frame = frame();
    draw_character(&mut frame, Screen::Bottom, 0, 300, 0xFF_FFFF, b'_');
    assert!(lit(&frame).iter().any(|pixel| pixel * 3 < TOP_SIZE));
}

#[test]
fn long_lines_go_on_below() {
    let mut frame = frame();
    let text = [b'a'; 41];
    // The bottom screen holds 39 characters from 8 pixels in.
    assert_eq!(
        draw_string(&mut frame, Screen::Bottom, 8, 0, 0xFF_FFFF, &text),
        SPACING_Y
    );
    assert_eq!(
        draw_string(&mut frame, Screen::Top, 8, 0, 0xFF_FFFF, b"a\nb\0\nc"),
        SPACING_Y
    );
}
