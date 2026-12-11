//! `serde_json` with where it stopped: the decode that a body which is not JSON gets on every target.

use serde::de::DeserializeOwned;

use crate::path::Stop;

/// Decodes `body` with `serde_json`. A failure gives where the decode stopped and the message, without its position.
pub(super) fn located<T: DeserializeOwned>(body: &[u8]) -> Result<T, (Stop, String)> {
    crate::path::forget_nested();
    let mut d = serde_json::Deserializer::from_slice(body);
    let decoded = T::deserialize(crate::integral::Ints(&mut d)).and_then(|value| d.end().map(|()| value));
    decoded.map_err(|e| {
        // `serde_json` says where it stopped as a line and a column of bytes.
        let lines = body.split_inclusive(|b| *b == b'\n').take(e.line().saturating_sub(1));
        let read = lines.map(<[u8]>::len).sum::<usize>() + e.column();
        (Stop { read, in_value: e.is_data(), ended: e.is_eof(), checked: true }, crate::text::without_position(&e))
    })
}

/// Returns whether `body` fails to decode with `serde_json` for another reason than its end.
pub(super) fn fails_before_its_end<T: DeserializeOwned>(body: &[u8]) -> bool {
    located::<T>(body).is_err_and(|(stop, _)| !stop.ended)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    /// A value decoded from its own text, as a field with untyped keywords is.
    struct Holders;

    impl<'de> Deserialize<'de> for Holders {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            crate::tagged::read_once::<_, Vec<String>>(d).map(|_| Self)
        }
    }

    #[derive(Deserialize)]
    struct Badge {
        #[expect(dead_code, reason = "decoded only to see where it fails")]
        holders: Holders,
    }

    /// Where a value decoded from its own text failed outlives the probe, which decodes again.
    #[test]
    fn a_failure_inside_a_value_decoded_once_keeps_its_place() {
        let body = br#"{"holders": [{}, "owner"], "label": "gold"}"#;
        let Err((stop, _)) = super::located::<Badge>(body) else { panic!("decoded") };
        let probe = |b: &[u8]| super::located::<Badge>(b).is_err_and(|(stop, _)| !stop.ended);
        assert_eq!(crate::path::at(body, &stop, probe), "/holders/0");
    }

    /// A body that is not JSON is located as `serde_json` reads it, whichever engine decodes it first.
    #[test]
    fn a_body_that_is_not_json_is_located_as_it_reads() {
        let body = br#"{"holders": [true, [1], {}], "half: {}}"#;
        let Err((stop, _)) = crate::json::from_slice::<Badge>(body) else { panic!("decoded") };
        let probe = |b: &[u8]| crate::json::fails_before_its_end::<Badge>(&stop, b);
        assert_eq!(crate::path::at(body, &stop, probe), "/holders/0");
    }
}
