//! The pipe protocol between `diescope sampler` and its parent. A frame is a `u32`
//! little-endian length, then that many bytes of one `postcard`-encoded `Request` or
//! `Response`. Values cross as their 8 bytes, so samples are bit-exact, NaN included.
//!
//! The parent asks; the child answers each `Set` or `Drain` with any `Samples` and
//! `Timing` frames, then `Ok` or `Err`. Everything a reader should know reaches the
//! parent as it happens, in those frames or in the hello, so it survives the child.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// A frame longer than this is a protocol error, not an allocation.
const MAX_FRAME: u32 = 16 << 20;

/// A sample as it crosses: start and end (ns) and the values.
pub(crate) type Sample = (u64, u64, Vec<f64>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Request {
    Set { on: bool, disable: bool },
    Drain,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Response {
    /// The child's first frame: what it samples, and the notes that hold for its life.
    Hello {
        label: String,
        chip: String,
        /// Values in each sample.
        values: u32,
        /// Samples the counter image holds; 0 when the source doesn't say.
        room: u32,
        notes: Vec<String>,
        /// `ChipSource::interval_varies`: the samples' spacing can differ from the
        /// interval asked for.
        interval_varies: bool,
    },
    Samples(Vec<Sample>),
    /// Counter image fills, samples that lost their timing, and samples the source
    /// dropped for reasons it words itself (`Served::take_noted`), since the last.
    Timing {
        fills: u64,
        untimed: u64,
        noted: Vec<(String, u64, bool)>,
    },
    /// Ends a successful `Set` or `Drain`.
    Ok,
    /// Ends a failed one: the error as text.
    Err(String),
}

/// Most bytes a sample of `values` values takes in a `Samples` frame: two varint times, a
/// varint length, and the values.
fn sample_bytes(values: usize) -> usize {
    30 + 8 * values
}

fn bad(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

fn write_frame(w: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let body = postcard::to_stdvec(message).map_err(|e| bad(e.to_string()))?;
    let len = u32::try_from(body.len())
        .ok()
        .filter(|&n| n <= MAX_FRAME)
        .ok_or_else(|| bad("frame too long"))?;
    let mut b = Vec::with_capacity(body.len() + 4);
    b.extend_from_slice(&len.to_le_bytes());
    b.extend_from_slice(&body);
    w.write_all(&b)?;
    w.flush()
}

/// The next frame's message, or `None` at a clean end of stream: one that ends between
/// frames. Ending inside one, header included, is an error.
fn read_frame<T: DeserializeOwned>(r: &mut impl Read) -> io::Result<Option<T>> {
    let mut len = [0u8; 4];
    let first = loop {
        match r.read(&mut len[..1]) {
            Ok(n) => break n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    };
    if first == 0 {
        return Ok(None);
    }
    r.read_exact(&mut len[1..])
        .map_err(|_| bad("frame header ends early"))?;
    let len = u32::from_le_bytes(len);
    if len == 0 || len > MAX_FRAME {
        return Err(bad(format!("frame length {len}")));
    }
    let mut body = vec![0u8; len as usize];
    r.read_exact(&mut body)?;
    let (message, rest) = postcard::take_from_bytes(&body).map_err(|e| bad(e.to_string()))?;
    if !rest.is_empty() {
        return Err(bad("bytes after the payload"));
    }
    Ok(Some(message))
}

pub(crate) fn write_request(w: &mut impl Write, r: &Request) -> io::Result<()> {
    write_frame(w, r)
}

pub(crate) fn read_request(r: &mut impl Read) -> io::Result<Option<Request>> {
    read_frame(r)
}

pub(crate) fn write_response(w: &mut impl Write, r: &Response) -> io::Result<()> {
    write_frame(w, r)
}

pub(crate) fn read_response(r: &mut impl Read) -> io::Result<Option<Response>> {
    read_frame(r)
}

/// Writes `samples` in as many `Samples` frames as keep each well under the cap.
pub(crate) fn write_samples(w: &mut impl Write, samples: Vec<Sample>) -> io::Result<()> {
    let widest = samples.iter().map(|s| s.2.len()).max().unwrap_or(0);
    let per_frame = ((MAX_FRAME as usize / 2) / sample_bytes(widest)).max(1);
    let mut rest = samples;
    while !rest.is_empty() {
        let tail = rest.split_off(per_frame.min(rest.len()));
        write_response(w, &Response::Samples(rest))?;
        rest = tail;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(r: &Response) -> Response {
        let mut b = Vec::new();
        write_response(&mut b, r).unwrap();
        read_response(&mut b.as_slice()).unwrap().unwrap()
    }

    #[test]
    fn every_frame_round_trips_and_values_stay_bit_exact() {
        let hello = Response::Hello {
            label: "cupti-pm".into(),
            chip: "GB205".into(),
            values: 12,
            room: 1000,
            notes: vec!["CUPTI recording on".into()],
            interval_varies: true,
        };
        assert_eq!(round_trip(&hello), hello);
        let nan = f64::from_bits(0x7ff8_0000_dead_beef);
        let samples = Response::Samples(vec![
            (1, 2, vec![0.1, f64::INFINITY, -0.0, nan]),
            (2, 3, vec![]),
        ]);
        let Response::Samples(back) = round_trip(&samples) else {
            panic!("not samples");
        };
        let bits: Vec<u64> = back[0].2.iter().map(|v| v.to_bits()).collect();
        assert_eq!(
            bits,
            [
                0.1f64.to_bits(),
                f64::INFINITY.to_bits(),
                (-0.0f64).to_bits(),
                nan.to_bits()
            ]
        );
        assert_eq!((back[1].0, back[1].1, back[1].2.len()), (2, 3, 0));
        for r in [
            Response::Timing {
                fills: 2,
                untimed: 31,
                noted: vec![
                    ("dropped at a boundary".into(), 7, false),
                    ("misread".into(), 1, true),
                ],
            },
            Response::Ok,
            Response::Err("decode failed".into()),
            Response::Samples(vec![]),
        ] {
            assert_eq!(round_trip(&r), r);
        }
        for q in [
            Request::Set {
                on: true,
                disable: false,
            },
            Request::Drain,
            Request::Quit,
        ] {
            let mut b = Vec::new();
            write_request(&mut b, &q).unwrap();
            assert_eq!(read_request(&mut b.as_slice()).unwrap(), Some(q));
        }
    }

    /// A drain larger than the cap goes out in several frames, all under it.
    #[test]
    fn large_drains_split_into_frames_under_the_cap() {
        let values = 1000;
        let n = MAX_FRAME as usize / sample_bytes(values) + 10;
        let samples: Vec<Sample> = (0..n as u64)
            .map(|i| (i, i + 1, vec![1.0; values]))
            .collect();
        let mut b = Vec::new();
        write_samples(&mut b, samples).unwrap();
        let mut r = b.as_slice();
        let (mut frames, mut got) = (0, 0);
        while let Some(Response::Samples(s)) = read_response(&mut r).unwrap() {
            frames += 1;
            got += s.len();
        }
        assert_eq!((frames, got), (3, n));
        let mut b = Vec::new();
        write_samples(&mut b, Vec::new()).unwrap();
        assert!(b.is_empty());
    }

    #[test]
    fn an_empty_stream_ends_cleanly_and_bad_frames_are_errors() {
        assert_eq!(read_response(&mut [].as_slice()).unwrap(), None);
        let err = |b: &[u8]| read_response(&mut &b[..]).unwrap_err().to_string();
        // A stream that ends inside a frame's header is broken, not finished.
        assert_eq!(err(&[5]), "frame header ends early");
        assert_eq!(err(&[5, 0, 0]), "frame header ends early");
        // A length past the cap, zero, and a body shorter than its length.
        assert_eq!(
            err(&(MAX_FRAME + 1).to_le_bytes()),
            format!("frame length {}", MAX_FRAME + 1)
        );
        assert_eq!(err(&0u32.to_le_bytes()), "frame length 0");
        assert!(err(&[5, 0, 0, 0, 3]).contains("fill whole buffer"));
        // A body that isn't a response, and one with bytes left over.
        assert!(!err(&[1, 0, 0, 0, 99]).is_empty());
        let mut b = Vec::new();
        write_response(&mut b, &Response::Ok).unwrap();
        b[0] += 1;
        b.push(0);
        assert_eq!(err(&b), "bytes after the payload");
    }
}
