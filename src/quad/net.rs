//! Judges positions with the net in `assets/quad`, which Tetrarch trained for this kind of game: 3840
//! inputs (whose piece of which kind on which square, seen from one player), then 256, 32 and 32 neurons, all in
//! whole numbers. Who is still playing and how far ahead one is go straight to the second layer.

use super::board::{At, Board, CROWNED, Changes, QUEEN, kind_of, side_of};
use super::{Side, Square};
use pulp::Arch;
use std::sync::LazyLock;

static FILE: &[u8] = include_bytes!("../../assets/quad/net.nnue");

const FIRST: usize = 256;
const MORE: usize = 7;
/// With a little room, so that it can be read in whole vectors.
const SECOND_IN: usize = FIRST + 16;
const SECOND: usize = 32;
const INPUTS: usize = 4 * 6 * 160;
const SHIFT: i32 = 6;
const MOST: i32 = 127;

struct Net {
    first: Vec<[i16; FIRST]>,
    first_bias: [i32; FIRST],
    second: [[i16; SECOND_IN]; SECOND],
    second_bias: [i32; SECOND],
    third: [[i16; SECOND]; SECOND],
    third_bias: [i32; SECOND],
    last: [i32; SECOND],
    last_bias: i32,
    /// The number of a square for each player who looks at the board.
    squares: [[u8; 256]; 4],
}

static NET: LazyLock<Box<Net>> = LazyLock::new(|| Box::new(read(FILE)));
static ARCH: LazyLock<Arch> = LazyLock::new(Arch::new);

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (head, rest) = self.0.split_first_chunk().expect("the net is complete");
        self.0 = rest;
        *head
    }

    fn i8(&mut self) -> i8 {
        i8::from_le_bytes(self.take())
    }

    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.take())
    }
}

fn read(file: &[u8]) -> Net {
    let mut file = Reader(file);
    let head: [i32; 11] = std::array::from_fn(|_| file.i32());
    let shape = [2, INPUTS as i32, FIRST as i32, MORE as i32, SECOND as i32, SECOND as i32, SHIFT, SHIFT, SHIFT, 0];
    assert_eq!((head[0].to_le_bytes(), &head[1..]), (*b"TTNN", &shape[..]), "another kind of net");
    let mut squares = [[0; 256]; 4];
    let numbers: Vec<_> = Square::all().collect();
    for side in Side::ALL {
        for square in &numbers {
            let (file, rank) = side.sees(*square);
            let seen = numbers.iter().position(|s| (s.x(), s.y()) == (file, rank));
            squares[side as usize][super::board::at(*square) as usize] = seen.map_or(0, |n| n as u8);
        }
    }
    let net = Net {
        first: (0..INPUTS).map(|_| std::array::from_fn(|_| i16::from_le_bytes(file.take()))).collect(),
        first_bias: std::array::from_fn(|_| file.i32()),
        second: std::array::from_fn(|_| {
            let mut row = [0; SECOND_IN];
            row[..FIRST + MORE].fill_with(|| file.i8().into());
            row
        }),
        second_bias: std::array::from_fn(|_| file.i32()),
        third: std::array::from_fn(|_| std::array::from_fn(|_| file.i8().into())),
        third_bias: std::array::from_fn(|_| file.i32()),
        last: std::array::from_fn(|_| file.i8().into()),
        last_bias: file.i32(),
        squares,
    };
    assert!(file.0.is_empty());
    net
}

fn input(man: u8, at: At, viewer: usize) -> usize {
    let whose = (side_of(man) + 4 - viewer) % 4;
    let kind = if kind_of(man) == CROWNED { QUEEN } else { kind_of(man) };
    (whose * 6 + kind as usize) * 160 + NET.squares[viewer][at as usize] as usize
}

/// What the first layer makes of a position. It changes little from move to move.
#[derive(Clone)]
#[repr(align(64))]
pub struct Sums([i32; FIRST]);

impl Default for Sums {
    fn default() -> Self {
        Self([0; FIRST])
    }
}

impl Sums {
    pub fn of(board: &Board, viewer: usize) -> Self {
        let mut sums = Self(NET.first_bias);
        for (man, at) in board.all() {
            for (sum, weight) in sums.0.iter_mut().zip(&NET.first[input(man, at, viewer)]) {
                *sum += i32::from(*weight);
            }
        }
        sums
    }

    /// Those after a move, from those before it.
    pub fn follow(&mut self, before: &Self, changes: &Changes, viewer: usize) {
        let mut from: Option<&Self> = Some(before);
        let mut came = changes.iter().filter(|c| c.came).map(|c| &NET.first[input(c.man, c.at, viewer)]);
        let mut left = changes.iter().filter(|c| !c.came).map(|c| &NET.first[input(c.man, c.at, viewer)]);
        static NOTHING: [i16; FIRST] = [0; FIRST];
        loop {
            let (plus, minus) = (came.next(), left.next());
            if plus.is_none() && minus.is_none() && from.is_none() {
                return;
            }
            let (plus, minus) = (plus.unwrap_or(&NOTHING), minus.unwrap_or(&NOTHING));
            match from.take() {
                Some(before) => ARCH.dispatch(
                    #[inline(always)]
                    || {
                        for n in 0..FIRST {
                            self.0[n] = before.0[n] + i32::from(plus[n]) - i32::from(minus[n]);
                        }
                    },
                ),
                None => ARCH.dispatch(
                    #[inline(always)]
                    || {
                        for n in 0..FIRST {
                            self.0[n] += i32::from(plus[n]) - i32::from(minus[n]);
                        }
                    },
                ),
            }
        }
    }

    /// How good the position is for `viewer`, in hundredths of a pawn.
    pub fn judge(&self, board: &Board, viewer: usize, use_points: bool) -> i32 {
        let net = &**NET;
        let mut seen = [0_i16; SECOND_IN];
        for n in 0..4 {
            seen[FIRST + n] = if board.lives((viewer + n) % 4) { MOST as i16 } else { 0 };
        }
        if use_points {
            for n in 1..4 {
                let ahead = board.points[viewer] - board.points[(viewer + n) % 4];
                seen[FIRST + 3 + n] = ahead.clamp(-MOST, MOST) as i16;
            }
        }
        for n in 0..FIRST {
            seen[n] = (self.0[n] >> SHIFT).clamp(0, MOST) as i16;
        }
        let second = layer(&seen, &net.second, &net.second_bias);
        let third = layer(&second, &net.third, &net.third_bias);
        let sum: i32 = third.iter().zip(&net.last).map(|(a, w)| i32::from(*a) * w).sum();
        (sum + net.last_bias) >> SHIFT
    }
}

/// `N` is a multiple of 16.
fn layer<const N: usize>(from: &[i16; N], weights: &[[i16; N]; SECOND], bias: &[i32; SECOND]) -> [i16; SECOND] {
    let mut out = [0; SECOND];
    #[cfg(target_arch = "x86_64")]
    if let Some(simd) = *AVX2 {
        simd.vectorize(fast::Layer { from, weights, bias, out: &mut out });
        return out;
    }
    for n in 0..SECOND {
        let sum: i32 = from.iter().zip(&weights[n]).map(|(a, w)| i32::from(*a) * i32::from(*w)).sum();
        out[n] = ((sum + bias[n]) >> SHIFT).clamp(0, MOST) as i16;
    }
    out
}

#[cfg(target_arch = "x86_64")]
static AVX2: LazyLock<Option<pulp::x86::V3>> = LazyLock::new(pulp::x86::V3::try_new);

/// The same with vector instructions, which is about ten times as fast.
#[cfg(target_arch = "x86_64")]
mod fast {
    use super::{MOST, SECOND, SHIFT};
    use std::arch::x86_64::__m256i;

    pub struct Layer<'a, const N: usize> {
        pub from: &'a [i16; N],
        pub weights: &'a [[i16; N]; SECOND],
        pub bias: &'a [i32; SECOND],
        pub out: &'a mut [i16; SECOND],
    }

    impl<const N: usize> pulp::NullaryFnOnce for Layer<'_, N> {
        type Output = ();

        #[inline(always)]
        fn call(self) {
            let Some(simd) = *super::AVX2 else { return };
            let load = |from: &[i16; 16]| -> __m256i { pulp::cast(*from) };
            let from = self.from.as_chunks::<16>().0;
            for n in 0..SECOND {
                let row = self.weights[n].as_chunks::<16>().0;
                let mut sum = simd.avx._mm256_setzero_si256();
                for k in 0..from.len().min(row.len()) {
                    sum = simd.avx2._mm256_add_epi32(sum, simd.avx2._mm256_madd_epi16(load(&from[k]), load(&row[k])));
                }
                let parts: [i32; 8] = pulp::cast(sum);
                let sum = parts[0] + parts[1] + parts[2] + parts[3] + parts[4] + parts[5] + parts[6] + parts[7];
                self.out[n] = ((sum + self.bias[n]) >> SHIFT).clamp(0, MOST) as i16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Piece;
    use crate::quad::Position;

    #[test]
    fn everyone_stands_alike_at_the_start_and_material_counts() {
        let position = Position::default();
        let judge = |position: &Position, viewer| {
            let board = Board::from(position);
            Sums::of(&board, viewer).judge(&board, viewer, true)
        };
        let start = judge(&position, 0);
        assert!((1..4).all(|viewer| judge(&position, viewer) == start));
        let without = |side: Side, piece: Piece| {
            let mut position = position.clone();
            let (at, _) = position.men().find(|(_, m)| (m.side, m.piece) == (side, piece)).unwrap();
            position.men[at.0 as usize] = None;
            judge(&position, 0)
        };
        let losses = [Piece::Pawn, Piece::Knight, Piece::Rook, Piece::Queen].map(|p| without(Side::Red, p));
        // A missing pawn opens lines, which can be worth it this early.
        assert!(losses[3] < losses[2] && losses[2] < losses[1] && losses[1] < start, "{start}: {losses:?}");
        assert!([Side::Blue, Side::Yellow, Side::Green].into_iter().all(|s| without(s, Piece::Queen) > start));
        let mut ahead = position.clone();
        ahead.points[0] = 20;
        assert!(judge(&ahead, 0) > start && judge(&ahead, 1) < start);
    }

    #[test]
    fn sums_follow_the_moves() {
        let mut board = Board::from(&Position::default());
        let mut sums: [Sums; 4] = std::array::from_fn(|v| Sums::of(&board, v));
        let mut seed = 5_usize;
        for _ in 0..400 {
            let mut steps = Vec::new();
            board.moves(false, &mut steps);
            let mut legal: Vec<_> = steps.into_iter().filter_map(|s| { let mut b = board.clone(); b.make(s).map(|c| (b, c)) }).collect();
            if legal.is_empty() {
                board.strand();
                if board.living() < 2 { break; }
                continue;
            }
            seed = seed.wrapping_mul(48271) % 0x7fff_ffff;
            let (next, changes) = legal.swap_remove(seed % legal.len());
            for (viewer, sums) in sums.iter_mut().enumerate() {
                let before = sums.clone();
                sums.follow(&before, &changes, viewer);
                assert!(sums.0 == Sums::of(&next, viewer).0);
            }
            board = next;
        }
    }
}
