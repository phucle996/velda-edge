#[rustfmt::skip]
static HUFFMAN_CODES: [(u32, u8); 257] = [
    (0x1ff8, 13),
    (0x7fffd8, 23),
    (0xfffffe2, 28),
    (0xfffffe3, 28),
    (0xfffffe4, 28),
    (0xfffffe5, 28),
    (0xfffffe6, 28),
    (0xfffffe7, 28),
    (0xfffffe8, 28),
    (0xffffea, 24),
    (0x3ffffffc, 30),
    (0xfffffe9, 28),
    (0xfffffea, 28),
    (0x3ffffffd, 30),
    (0xfffffeb, 28),
    (0xfffffec, 28),
    (0xfffffed, 28),
    (0xfffffee, 28),
    (0xfffffef, 28),
    (0xffffff0, 28),
    (0xffffff1, 28),
    (0xffffff2, 28),
    (0x3ffffffe, 30),
    (0xffffff3, 28),
    (0xffffff4, 28),
    (0xffffff5, 28),
    (0xffffff6, 28),
    (0xffffff7, 28),
    (0xffffff8, 28),
    (0xffffff9, 28),
    (0xffffffa, 28),
    (0xffffffb, 28),
    (0x14, 6),
    (0x3f8, 10),
    (0x3f9, 10),
    (0xffa, 12),
    (0x1ff9, 13),
    (0x15, 6),
    (0xf8, 8),
    (0x7fa, 11),
    (0x3fa, 10),
    (0x3fb, 10),
    (0xf9, 8),
    (0x7fb, 11),
    (0xfa, 8),
    (0x16, 6),
    (0x17, 6),
    (0x18, 6),
    (0x0, 5),
    (0x1, 5),
    (0x2, 5),
    (0x19, 6),
    (0x1a, 6),
    (0x1b, 6),
    (0x1c, 6),
    (0x1d, 6),
    (0x1e, 6),
    (0x1f, 6),
    (0x5c, 7),
    (0xfb, 8),
    (0x7ffc, 15),
    (0x20, 6),
    (0xffb, 12),
    (0x3fc, 10),
    (0x1ffa, 13),
    (0x21, 6),
    (0x5d, 7),
    (0x5e, 7),
    (0x5f, 7),
    (0x60, 7),
    (0x61, 7),
    (0x62, 7),
    (0x63, 7),
    (0x64, 7),
    (0x65, 7),
    (0x66, 7),
    (0x67, 7),
    (0x68, 7),
    (0x69, 7),
    (0x6a, 7),
    (0x6b, 7),
    (0x6c, 7),
    (0x6d, 7),
    (0x6e, 7),
    (0x6f, 7),
    (0x70, 7),
    (0x71, 7),
    (0x72, 7),
    (0xfc, 8),
    (0x73, 7),
    (0xfd, 8),
    (0x1ffb, 13),
    (0x7fff0, 19),
    (0x1ffc, 13),
    (0x3ffc, 14),
    (0x22, 6),
    (0x7ffd, 15),
    (0x3, 5),
    (0x23, 6),
    (0x4, 5),
    (0x24, 6),
    (0x5, 5),
    (0x25, 6),
    (0x26, 6),
    (0x27, 6),
    (0x6, 5),
    (0x74, 7),
    (0x75, 7),
    (0x28, 6),
    (0x29, 6),
    (0x2a, 6),
    (0x7, 5),
    (0x2b, 6),
    (0x76, 7),
    (0x2c, 6),
    (0x8, 5),
    (0x9, 5),
    (0x2d, 6),
    (0x77, 7),
    (0x78, 7),
    (0x79, 7),
    (0x7a, 7),
    (0x7b, 7),
    (0x7ffe, 15),
    (0x7fc, 11),
    (0x3ffd, 14),
    (0x1ffd, 13),
    (0xffffffc, 28),
    (0xfffe6, 20),
    (0x3fffd2, 22),
    (0xfffe7, 20),
    (0xfffe8, 20),
    (0x3fffd3, 22),
    (0x3fffd4, 22),
    (0x3fffd5, 22),
    (0x7fffd9, 23),
    (0x3fffd6, 22),
    (0x7fffda, 23),
    (0x7fffdb, 23),
    (0x7fffdc, 23),
    (0x7fffdd, 23),
    (0x7fffde, 23),
    (0xffffeb, 24),
    (0x7fffdf, 23),
    (0xffffec, 24),
    (0xffffed, 24),
    (0x3fffd7, 22),
    (0x7fffe0, 23),
    (0xffffee, 24),
    (0x7fffe1, 23),
    (0x7fffe2, 23),
    (0x7fffe3, 23),
    (0x7fffe4, 23),
    (0x1fffdc, 21),
    (0x3fffd8, 22),
    (0x7fffe5, 23),
    (0x3fffd9, 22),
    (0x7fffe6, 23),
    (0x7fffe7, 23),
    (0xffffef, 24),
    (0x3fffda, 22),
    (0x1fffdd, 21),
    (0xfffe9, 20),
    (0x3fffdb, 22),
    (0x3fffdc, 22),
    (0x7fffe8, 23),
    (0x7fffe9, 23),
    (0x1fffde, 21),
    (0x7fffea, 23),
    (0x3fffdd, 22),
    (0x3fffde, 22),
    (0xfffff0, 24),
    (0x1fffdf, 21),
    (0x3fffdf, 22),
    (0x7fffeb, 23),
    (0x7fffec, 23),
    (0x1fffe0, 21),
    (0x1fffe1, 21),
    (0x3fffe0, 22),
    (0x1fffe2, 21),
    (0x7fffed, 23),
    (0x3fffe1, 22),
    (0x7fffee, 23),
    (0x7fffef, 23),
    (0xfffea, 20),
    (0x3fffe2, 22),
    (0x3fffe3, 22),
    (0x3fffe4, 22),
    (0x7ffff0, 23),
    (0x3fffe5, 22),
    (0x3fffe6, 22),
    (0x7ffff1, 23),
    (0x3ffffe0, 26),
    (0x3ffffe1, 26),
    (0xfffeb, 20),
    (0x7fff1, 19),
    (0x3fffe7, 22),
    (0x7ffff2, 23),
    (0x3fffe8, 22),
    (0x1ffffec, 25),
    (0x3ffffe2, 26),
    (0x3ffffe3, 26),
    (0x3ffffe4, 26),
    (0x7ffffde, 27),
    (0x7ffffdf, 27),
    (0x3ffffe5, 26),
    (0xfffff1, 24),
    (0x1ffffed, 25),
    (0x7fff2, 19),
    (0x1fffe3, 21),
    (0x3ffffe6, 26),
    (0x7ffffe0, 27),
    (0x7ffffe1, 27),
    (0x3ffffe7, 26),
    (0x7ffffe2, 27),
    (0xfffff2, 24),
    (0x1fffe4, 21),
    (0x1fffe5, 21),
    (0x3ffffe8, 26),
    (0x3ffffe9, 26),
    (0xffffffd, 28),
    (0x7ffffe3, 27),
    (0x7ffffe4, 27),
    (0x7ffffe5, 27),
    (0xfffec, 20),
    (0xfffff3, 24),
    (0xfffed, 20),
    (0x1fffe6, 21),
    (0x3fffe9, 22),
    (0x1fffe7, 21),
    (0x1fffe8, 21),
    (0x7ffff3, 23),
    (0x3fffea, 22),
    (0x3fffeb, 22),
    (0x1ffffee, 25),
    (0x1ffffef, 25),
    (0xfffff4, 24),
    (0xfffff5, 24),
    (0x3ffffea, 26),
    (0x7ffff4, 23),
    (0x3ffffeb, 26),
    (0x7ffffe6, 27),
    (0x3ffffec, 26),
    (0x3ffffed, 26),
    (0x7ffffe7, 27),
    (0x7ffffe8, 27),
    (0x7ffffe9, 27),
    (0x7ffffea, 27),
    (0x7ffffeb, 27),
    (0xffffffe, 28),
    (0x7ffffec, 27),
    (0x7ffffed, 27),
    (0x7ffffee, 27),
    (0x7ffffef, 27),
    (0x7fffff0, 27),
    (0x3ffffee, 26),
    (0x3fffffff, 30),
];

#[inline]
pub(crate) fn encoded_huffman_len(input: &[u8]) -> usize {
    let mut bits = 0usize;
    for &b in input {
        bits += HUFFMAN_CODES[b as usize].1 as usize;
    }
    bits.div_ceil(8)
}

#[inline]
pub(crate) fn encode_huffman(input: &[u8], dst: &mut bytes::BytesMut) {
    use bytes::BufMut;
    dst.reserve(input.len());

    let mut current: u64 = 0;
    let mut bits: u8 = 0;

    for &byte in input {
        let (code, len) = HUFFMAN_CODES[byte as usize];
        current = (current << len) | (code as u64);
        bits += len;

        if bits >= 32 {
            bits -= 32;
            dst.put_u32((current >> bits) as u32);
        }
    }

    while bits >= 8 {
        bits -= 8;
        dst.put_u8((current >> bits) as u8);
    }

    if bits > 0 {
        let pad = 8 - bits;
        current = (current << pad) | ((1u64 << pad) - 1);
        dst.put_u8(current as u8);
    }
}

#[derive(Clone, Copy)]
struct HuffmanNode {
    children: [u16; 2],
    sym: u16,
}

const NIBBLE_FLAG_EMIT: u8 = 0x01;
const NIBBLE_FLAG_FAIL: u8 = 0x02;

#[derive(Clone, Copy)]
#[repr(C)]
struct NibbleTransition {
    next_state: u16,
    sym: u8,
    flags: u8,
}

struct HuffmanDecoderAutomaton {
    transitions: Vec<NibbleTransition>,
    valid_eof: Vec<bool>,
}

static HUFFMAN_AUTOMATON: std::sync::OnceLock<HuffmanDecoderAutomaton> = std::sync::OnceLock::new();

fn get_huffman_automaton() -> &'static HuffmanDecoderAutomaton {
    HUFFMAN_AUTOMATON.get_or_init(|| {
        let mut nodes = vec![HuffmanNode {
            children: [0, 0],
            sym: 0xffff,
        }];
        for (sym, &(code, len)) in HUFFMAN_CODES.iter().enumerate() {
            let mut curr = 0;
            for i in (0..len).rev() {
                let bit = ((code >> i) & 1) as usize;
                let next = nodes[curr].children[bit];
                if next == 0 {
                    let new_idx = nodes.len() as u16;
                    nodes.push(HuffmanNode {
                        children: [0, 0],
                        sym: 0xffff,
                    });
                    nodes[curr].children[bit] = new_idx;
                    curr = new_idx as usize;
                } else {
                    curr = next as usize;
                }
            }
            nodes[curr].sym = sym as u16;
        }

        let num_states = nodes.len();
        let mut transitions = vec![
            NibbleTransition {
                next_state: 0,
                sym: 0,
                flags: NIBBLE_FLAG_FAIL,
            };
            num_states * 16
        ];

        for state in 0..num_states {
            if nodes[state].sym != 0xffff {
                continue;
            }
            for nib in 0..16usize {
                let mut curr = state;
                let mut sym = 0u8;
                let mut flags = 0u8;

                for shift in (0..4).rev() {
                    let bit = (nib >> shift) & 1;
                    let next = nodes[curr].children[bit] as usize;
                    if next == 0 {
                        flags = NIBBLE_FLAG_FAIL;
                        break;
                    }
                    curr = next;
                    if nodes[curr].sym != 0xffff {
                        let s = nodes[curr].sym;
                        if s == 256 {
                            flags = NIBBLE_FLAG_FAIL;
                            break;
                        }
                        sym = s as u8;
                        flags |= NIBBLE_FLAG_EMIT;
                        curr = 0;
                    }
                }

                transitions[state * 16 + nib] = NibbleTransition {
                    next_state: curr as u16,
                    sym,
                    flags,
                };
            }
        }

        let mut valid_eof = vec![false; num_states];
        let mut eof_curr = 0usize;
        valid_eof[0] = true;
        for _ in 0..7 {
            eof_curr = nodes[eof_curr].children[1] as usize;
            if eof_curr == 0 {
                break;
            }
            valid_eof[eof_curr] = true;
        }

        HuffmanDecoderAutomaton {
            transitions,
            valid_eof,
        }
    })
}

pub fn decode_huffman_into(input: &[u8], out: &mut bytes::BytesMut) -> Option<()> {
    let automaton = get_huffman_automaton();
    let table = automaton.transitions.as_slice();
    let start_len = out.len();
    let mut state = 0usize;

    for &byte in input {
        let hi_nib = (byte >> 4) as usize;
        let t_hi = *table.get(state * 16 + hi_nib)?;
        if (t_hi.flags & NIBBLE_FLAG_FAIL) != 0 {
            out.truncate(start_len);
            return None;
        }
        if (t_hi.flags & NIBBLE_FLAG_EMIT) != 0 {
            bytes::BufMut::put_u8(out, t_hi.sym);
        }
        state = t_hi.next_state as usize;

        let lo_nib = (byte & 0x0f) as usize;
        let t_lo = *table.get(state * 16 + lo_nib)?;
        if (t_lo.flags & NIBBLE_FLAG_FAIL) != 0 {
            out.truncate(start_len);
            return None;
        }
        if (t_lo.flags & NIBBLE_FLAG_EMIT) != 0 {
            bytes::BufMut::put_u8(out, t_lo.sym);
        }
        state = t_lo.next_state as usize;
    }

    if !*automaton.valid_eof.get(state)? {
        out.truncate(start_len);
        return None;
    }

    Some(())
}

pub fn decode_huffman_bytes(input: &[u8]) -> Option<Vec<u8>> {
    let automaton = get_huffman_automaton();
    let table = automaton.transitions.as_slice();
    let expanded_cap = input.len() + (input.len() >> 1).max(16);
    let mut out = Vec::with_capacity(expanded_cap);
    let mut state = 0usize;

    for &byte in input {
        let hi_nib = (byte >> 4) as usize;
        let t_hi = *table.get(state * 16 + hi_nib)?;
        if (t_hi.flags & NIBBLE_FLAG_FAIL) != 0 {
            return None;
        }
        if (t_hi.flags & NIBBLE_FLAG_EMIT) != 0 {
            out.push(t_hi.sym);
        }
        state = t_hi.next_state as usize;

        let lo_nib = (byte & 0x0f) as usize;
        let t_lo = *table.get(state * 16 + lo_nib)?;
        if (t_lo.flags & NIBBLE_FLAG_FAIL) != 0 {
            return None;
        }
        if (t_lo.flags & NIBBLE_FLAG_EMIT) != 0 {
            out.push(t_lo.sym);
        }
        state = t_lo.next_state as usize;
    }

    if !*automaton.valid_eof.get(state)? {
        return None;
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::BytesMut;

    #[test]
    fn huffman_codec() {
        let mut encoded = BytesMut::new();
        encode_huffman(b"www.example.com", &mut encoded);
        assert_eq!(
            &encoded[..],
            &[
                0xf1, 0xe3, 0xc2, 0xe5, 0xf2, 0x3a, 0x6b, 0xa0, 0xab, 0x90, 0xf4, 0xff
            ]
        );
        assert_eq!(
            decode_huffman_bytes(&encoded).as_deref(),
            Some(&b"www.example.com"[..])
        );

        for s in [
            "application/json",
            "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
            "/api/v1/workspaces/velda/metrics?interval=60s",
        ] {
            encoded.clear();
            encode_huffman(s.as_bytes(), &mut encoded);
            assert_eq!(encoded.len(), encoded_huffman_len(s.as_bytes()));
            assert_eq!(
                decode_huffman_bytes(&encoded).as_deref(),
                Some(s.as_bytes())
            );
        }

        assert!(decode_huffman_bytes(&[0xff]).is_none());
        assert!(decode_huffman_bytes(&[0x18]).is_none());
        assert!(decode_huffman_bytes(&[0xff, 0xff, 0xff, 0xff]).is_none());
    }
}
