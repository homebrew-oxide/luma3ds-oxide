// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads cheats from text and runs them on a small piece of memory.

use luma_cheats::{CheatList, Game, Random};

const BASE: u32 = 0x0800_0000;

struct TestGame {
    memory: [u8; 0x100],
    buttons: u32,
    touch: (u16, u16),
}

impl TestGame {
    const fn new() -> Self {
        Self {
            memory: [0; 0x100],
            buttons: 0,
            touch: (0, 0),
        }
    }

    fn part(&mut self, address: u32, size: usize) -> Option<&mut [u8]> {
        let start = address.checked_sub(BASE)? as usize;
        self.memory.get_mut(start..start + size)
    }

    fn word(&self, offset: usize) -> u32 {
        u32::from_le_bytes(*self.memory[offset..].first_chunk().unwrap())
    }

    fn set_word(&mut self, offset: usize, value: u32) {
        self.memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
}

impl Game for TestGame {
    fn read(&mut self, address: u32, data: &mut [u8]) -> bool {
        let Some(part) = self.part(address, data.len()) else {
            return false;
        };
        data.copy_from_slice(part);
        true
    }

    fn write(&mut self, address: u32, data: &[u8]) -> bool {
        let Some(part) = self.part(address, data.len()) else {
            return false;
        };
        part.copy_from_slice(data);
        true
    }

    fn buttons(&mut self) -> u32 {
        self.buttons
    }

    fn touch(&mut self) -> (u16, u16) {
        self.touch
    }
}

fn load(text: &[u8]) -> Box<CheatList> {
    let mut list = Box::new(CheatList::new());
    let mut rest = text;
    let result: Result<(), ()> = list.load(|block| {
        let count = rest.len().min(block.len());
        block[..count].copy_from_slice(&rest[..count]);
        rest = &rest[count..];
        Ok(count)
    });
    result.unwrap();
    list
}

/// Runs codes and returns whether they worked.
fn run_on(game: &mut TestGame, codes: &str) -> bool {
    load(format!("[Test]\n{codes}").as_bytes()).run(0, game, &mut Random::new(1))
}

fn run(codes: &str) -> TestGame {
    let mut game = TestGame::new();
    assert!(run_on(&mut game, codes));
    game
}

#[test]
fn reads_names_and_codes() {
    let list = load(
        b"# comment\r\n\r\n[Empty]\r\n  [First]\t \r\n\t08000000 0000abCD \r\nDD000000 00000001\r\n\
          D3000000  08000000\n[Name that is longer than the thirty-eight bytes]\n00000000 00000001\n[Last]\n",
    );
    let names: Vec<_> = list.iter().map(|cheat| cheat.name).collect();
    assert_eq!(
        names,
        [&b"  [First]"[..], b"[Name that is longer than the thirty-e"]
    );
    let first = list.get(0);
    assert_eq!(first.codes, [0x0800_0000_0000_ABCD, 0xDD00_0000_0000_0001]);
    assert!(first.has_keys && first.is_valid && !first.is_active);
    assert!(!list.get(1).has_keys);
}

#[test]
fn a_zero_byte_ends_the_file() {
    let list = load(b"[A]\n00000000 00000001\n00000000 00000002\0\n[B]\n00000000 00000003\n");
    assert_eq!(list.len(), 1);
    assert_eq!(list.get(0).codes, [1, 2]);
}

#[test]
fn stops_when_the_memory_is_full() {
    let code = "00000000 00000001\n";
    // The entry takes the space of seven codes.
    let fits = format!("[A]\n{}", code.repeat(0x1000 - 7 - 1));
    assert_eq!(load(fits.as_bytes()).get(0).codes.len(), 0x1000 - 7 - 1);
    // One code more drops the whole cheat.
    assert!(load(format!("{fits}{code}").as_bytes()).is_empty());
}

#[test]
fn reports_only_the_first_read() {
    let mut list = CheatList::new();
    assert_eq!(list.load(|_| Err(7)), Err(7));
    let mut reads = 0;
    let result = list.load(|block| {
        reads += 1;
        block.fill(b'\n');
        block[..22].copy_from_slice(b"[A]\n00000000 00000001\n");
        if reads == 1 { Ok(block.len()) } else { Err(7) }
    });
    assert_eq!(result, Ok(()));
    assert_eq!(list.len(), 1);
}

#[test]
fn writes_and_adds_offsets() {
    let game = run(
        "D3000000 08000000\n00000000 11223344\n10000004 AABB5566\n20000006 FFFFFF77\n\
                    D5000000 00000005\nD4000000 00000003\nD6000000 00000010\nD7000000 00000010\n",
    );
    assert_eq!(game.word(0), 0x1122_3344);
    assert_eq!(game.word(4), 0x0077_5566);
    assert_eq!(game.word(0x10), 8);
    // The offset went on by the size of the first write.
    assert_eq!(game.word(0x14), 8);
}

#[test]
fn a_bad_address_ends_the_cheat() {
    let mut game = TestGame::new();
    assert!(!run_on(
        &mut game,
        "08000000 00000001\n08000100 00000002\n08000004 00000003\n"
    ));
    assert_eq!((game.word(0), game.word(4)), (1, 0));
}

#[test]
fn conditions_nest() {
    let mut game = TestGame::new();
    game.set_word(0, 5);
    let is_valid = run_on(
        &mut game,
        "38000000 00000005\n48000000 00000006\n08000010 00000001\nD0000000 00000000\n08000014 00000001\n\
         D0000000 00000000\n08000018 00000001\n98000000 00000005\n98000000 FF000005\n0800001C 00000001\n",
    );
    assert!(is_valid);
    // 5 is not less than 5 for the first one, whatever the second one says.
    assert_eq!(
        [0x10, 0x14, 0x18, 0x1C].map(|at| game.word(at)),
        [0, 0, 1, 1]
    );
}

#[test]
fn asks_for_buttons_and_touches() {
    let codes = "DD000000 00000003\n08000000 00000001\nD2000000 00000000\n\
                 DE000001 00200010\n08000004 00000001\n";
    let mut game = TestGame::new();
    (game.buttons, game.touch) = (0b0110, (0, 0x21));
    assert!(run_on(&mut game, codes));
    assert_eq!((game.word(0), game.word(4)), (0, 0));
    (game.buttons, game.touch) = (0b0111, (0, 0x20));
    assert!(run_on(&mut game, codes));
    assert_eq!((game.word(0), game.word(4)), (1, 1));
}

#[test]
fn loops_run_as_often_as_they_say() {
    let game = run(
        "D3000000 08000000\nC0000000 00000003\nD4000000 00000001\nD6000000 00000000\n\
                    D1000000 00000000\nD6000000 00000000\nD2000000 00000000\n08000010 00000009\n",
    );
    assert_eq!([0, 4, 8, 12].map(|at| game.word(at)), [1, 2, 3, 3]);
    assert_eq!(game.word(0x10), 9);
}

#[test]
fn leaves_a_loop() {
    // Neither the codes up to the end of the loop run, nor the first one after it.
    let game = run(
        "C0000000 00000005\nD4000000 00000001\nD0000000 00000001\n08000004 00000001\n\
                    D1000000 00000000\n08000008 00000001\nD6000000 08000000\n",
    );
    assert_eq!((game.word(0), game.word(4), game.word(8)), (1, 0, 0));
}

#[test]
fn writes_bytes_of_the_next_lines() {
    let game = run("E8000001 00000009\n44332211 88776655\n00000099 00000000\n08000010 00000001\n");
    let expected = [0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0];
    assert_eq!(game.memory[..11], expected);
    assert_eq!(game.word(0x10), 1);
}

#[test]
fn calculates_like_the_processor() {
    let game = run(
        "D5000000 00000007\nF5000000 00000003\nFA000000 00000104\nD6000000 08000000\n\
                    D3000000 08000000\nF3000000 00000000\nF0000000 00000001\n00000004 40000000\n\
                    F2000004 3FC00000\n",
    );
    // Divided by zero.
    assert_eq!(game.word(0), u32::MAX);
    assert_eq!(f32::from_bits(game.word(4)), 3.0);
}

#[test]
fn searches_for_bytes() {
    let mut game = TestGame::new();
    game.memory[5..8].copy_from_slice(&[1, 2, 3]);
    // The bytes of the second number come first.
    let search = |range| {
        format!(
            "D3000000 08000000\nFE000003 {range:08X}\n00000000 00030201\n00000010 00000001\n\
             D5000000 00000000\nD5000000 00000000\nD5000000 00000000\n"
        )
    };
    // The last place in the range is not looked at.
    assert!(run_on(&mut game, &search(8)));
    assert_eq!(game.word(0x10), 0);
    assert!(run_on(&mut game, &search(9)));
    assert_eq!(game.word(0x10), 1);
}

#[test]
fn keeps_values_for_the_next_run() {
    let mut list =
        load(b"[A]\nDF000002 00010000\nD4000000 00000001\nDF000002 00020000\nD6000000 08000000\n");
    let mut game = TestGame::new();
    let mut random = Random::new(0);
    for count in 1..4 {
        assert!(list.run(0, &mut game, &mut random));
        assert_eq!(game.word(0), count);
    }
}

#[test]
fn scratch_memory_is_not_part_of_the_game() {
    let game = run("01E81FFC 00000007\nD9000000 01E81FFC\nD6000000 08000000\n");
    assert_eq!(game.word(0), 7);
    // It ends within these four bytes.
    assert!(!run_on(&mut TestGame::new(), "01E81FFD 00000007\n"));
}

#[test]
fn damaged_codes_do_not_leave_the_cheat() {
    let mut game = TestGame::new();
    for codes in [
        "E8000000 FFFFFFFF\n",
        "FE00FFFF FFFFFFFF\n",
        "FE000001 00000002\n",
        "FF000000 00000000\nFD000000 00000000\n",
        "F0F00000 00000000\n",
        "00000000 00000000\n",
        "DF000003 00000000\n",
    ] {
        assert!(!run_on(&mut game, codes), "{codes}");
    }
}
