//! Incremental decoding of the `/rules` response.
//!
//! A large configuration answers with tens of megabytes of JSON. Rules are decoded one by one as
//! chunks arrive, so only the unfinished tail of the response is ever buffered.

use std::borrow::Cow;

use serde::{
    Deserialize,
    de::{Error as _, IgnoredAny},
};
use serde_json::Deserializer;

use crate::{
    Error, Result,
    models::{Rule, RuleType},
};

/// One rule of a `/rules` response, borrowed from it unless its text had to be unescaped.
#[derive(Debug, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct RuleRef<'a> {
    #[serde(rename = "type")]
    pub rule_type: RuleType,
    #[serde(borrow)]
    pub payload: Cow<'a, str>,
    #[serde(borrow)]
    pub proxy: Cow<'a, str>,
}

impl From<RuleRef<'_>> for Rule {
    fn from(rule: RuleRef<'_>) -> Self {
        Self {
            rule_type: rule.rule_type,
            payload: rule.payload.into_owned(),
            proxy: rule.proxy.into_owned(),
        }
    }
}

/// What the next significant byte belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Expect {
    #[default]
    Object,
    FirstKey,
    Key,
    Colon {
        rules: bool,
    },
    Value {
        rules: bool,
    },
    MemberEnd,
    FirstRule,
    Rule,
    RuleEnd,
    Nothing,
}

#[derive(Default)]
pub(crate) struct RuleDecoder {
    expect: Expect,
    pending: Vec<u8>,
    /// Buffered length worth another attempt. Doubling keeps one huge value from being rescanned per chunk.
    retry_at: usize,
    seen_rules: bool,
}

impl RuleDecoder {
    pub(crate) fn push<E: From<Error>>(
        &mut self,
        chunk: &[u8],
        visit: &mut impl FnMut(RuleRef<'_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.pending.extend_from_slice(chunk);
        if self.pending.len() < self.retry_at {
            return Ok(());
        }
        self.decode(visit, false)
    }

    pub(crate) fn finish<E: From<Error>>(
        mut self,
        visit: &mut impl FnMut(RuleRef<'_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.decode(visit, true)?;
        if self.expect == Expect::Nothing {
            Ok(())
        } else {
            Err(invalid("unexpected end of the rules response").into())
        }
    }

    /// Consumes every complete token and leaves an unfinished one at the start of `pending`.
    fn decode<E: From<Error>>(
        &mut self,
        visit: &mut impl FnMut(RuleRef<'_>) -> std::result::Result<(), E>,
        ended: bool,
    ) -> std::result::Result<(), E> {
        let mut at = 0;
        loop {
            at += self.pending[at..].iter().take_while(|byte| is_space(**byte)).count();
            let rest = &self.pending[at..];
            let Some(&byte) = rest.first() else { break };
            let used = match self.expect {
                Expect::FirstRule | Expect::Rule if byte != b']' => match value::<RuleRef<'_>>(rest, ended)? {
                    Some((rule, used)) => {
                        visit(rule)?;
                        self.expect = Expect::RuleEnd;
                        Some(used)
                    }
                    None => None,
                },
                _ => self.envelope(at, byte, ended)?,
            };
            let Some(used) = used else { break };
            at += used;
        }
        self.pending.drain(..at);
        self.retry_at = self.pending.len() * 2;
        Ok(())
    }

    /// Advances over the token at `at`, which is anything but a rule. `None` asks for more input.
    fn envelope(&mut self, at: usize, byte: u8, ended: bool) -> Result<Option<usize>> {
        let rest = &self.pending[at..];
        let (next, used) = match (self.expect, byte) {
            (Expect::Object, b'{') => (Expect::FirstKey, 1),
            (Expect::FirstKey | Expect::MemberEnd, b'}') => (Expect::Nothing, 1),
            (Expect::MemberEnd, b',') => (Expect::Key, 1),
            (Expect::FirstKey | Expect::Key, b'"') => {
                let Some((key, used)) = value::<String>(rest, ended)? else {
                    return Ok(None);
                };
                let rules = key == "rules";
                if rules && std::mem::replace(&mut self.seen_rules, true) {
                    return Err(serde_json::Error::duplicate_field("rules").into());
                }
                (Expect::Colon { rules }, used)
            }
            (Expect::Colon { rules }, b':') => (Expect::Value { rules }, 1),
            (Expect::Value { rules: true }, b'[') => (Expect::FirstRule, 1),
            (Expect::Value { rules: false }, b'{' | b'[' | b'"') => {
                let Some((IgnoredAny, used)) = value(rest, ended)? else {
                    return Ok(None);
                };
                (Expect::MemberEnd, used)
            }
            (Expect::Value { rules: false }, _) => {
                // A number or literal only ends where the next token starts.
                let Some(used) = rest.iter().position(|&b| is_space(b) || matches!(b, b',' | b'}')) else {
                    return Ok(None);
                };
                serde_json::from_slice::<IgnoredAny>(&rest[..used])?;
                (Expect::MemberEnd, used)
            }
            (Expect::FirstRule | Expect::RuleEnd, b']') => (Expect::MemberEnd, 1),
            (Expect::RuleEnd, b',') => (Expect::Rule, 1),
            _ => return Err(invalid("unexpected token in the rules response")),
        };
        self.expect = next;
        Ok(Some(used))
    }
}

/// Decodes the value at the start of `input`, or returns `None` when more input may complete it.
///
/// A cut-off value is not always reported as an EOF: `-` alone is an invalid number. No error is
/// conclusive before the response `ended`.
fn value<'de, T: Deserialize<'de>>(input: &'de [u8], ended: bool) -> Result<Option<(T, usize)>> {
    let mut values = Deserializer::from_slice(input).into_iter::<T>();
    match values.next() {
        Some(Ok(value)) => Ok(Some((value, values.byte_offset()))),
        Some(Err(err)) if ended => Err(err.into()),
        _ => Ok(None),
    }
}

const fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn invalid(message: &str) -> Error {
    serde_json::Error::custom(message).into()
}

#[cfg(test)]
mod tests {
    use super::RuleDecoder;
    use crate::{
        Error,
        models::{Rule, Rules},
    };

    fn decode(body: &[u8], step: usize) -> Result<Vec<Rule>, Error> {
        let mut rules = Vec::new();
        let mut visit = |rule: super::RuleRef<'_>| {
            rules.push(rule.into());
            Ok::<_, Error>(())
        };
        let mut decoder = RuleDecoder::default();
        for chunk in body.chunks(step) {
            decoder.push(chunk, &mut visit)?;
        }
        decoder.finish(&mut visit)?;
        Ok(rules)
    }

    /// Any split of the response must accept and reject exactly what decoding it at once does.
    #[test]
    fn chunked_rules_match_whole_document_decoding() {
        let bodies = [
            r#"{"rules":[]}"#,
            "{}",
            " { \"rules\" : [ ] } \r\n",
            r#"{"rules":[{"index":0,"type":"DomainSuffix","payload":"example.com","proxy":"Work","size":-1,
                "extra":{"disabled":false,"hitAt":"0001-01-01T00:00:00Z","list":[1,{"a":"]}"}]}},
                {"type":"AND","payload":"((Network,udp) \u0026\u0026 (DstPort,443))","proxy":"节点 🚀"} ,
                {"type":"Future","payload":"quo\"te\\ \ud83d\ude80 ],}","proxy":"DIRECT"},{},
                {"type":"Match","payload":"","proxy":"DIRECT"}]}"#,
            r#"{"count":12,"ok":true,"none":null,"name":"x","meta":{"rules":[1]},"rules":[{"proxy":"A"}],"more":-1.5e3}"#,
            r#"{"rul\u0065s":[{"proxy":"A"}]}"#,
            // Rejected bodies.
            "",
            "null",
            "[",
            r#"{"rules":null}"#,
            r#"{"rules":{}}"#,
            r#"{"rules":[null]}"#,
            r#"{"rules":[7]}"#,
            r#"{"rules":["Match"]}"#,
            r#"{"rules":[{"payload":null}]}"#,
            r#"{"rules":[{"payload":"a","payload":"b"}]}"#,
            r#"{"rules":[{}],"rules":[{}]}"#,
            r#"{"rules":[{},]}"#,
            r#"{"rules":[,{}]}"#,
            r#"{"rules":[{} {}]}"#,
            r#"{"rules":[{}]"#,
            r#"{"rules":[{"payload":"a"#,
            r#"{"rules":[{}]}}"#,
            r#"{"rules":[{}],}"#,
            r#"{"rules" [{}]}"#,
            r#"{"a":tru,"rules":[]}"#,
            r#"{"a":1 2,"rules":[]}"#,
            "{rules:[]}",
            "{\"rules\":[\u{c}]}",
        ];
        for body in bodies {
            let expected = serde_json::from_str::<Rules>(body).ok().map(|reply| reply.rules);
            for step in 1..=body.len().max(1) {
                assert_eq!(
                    decode(body.as_bytes(), step).ok(),
                    expected,
                    "{step} bytes at a time: {body}"
                );
            }
        }
        assert!(decode(b"{\"rules\":[{\"payload\":\"\xff\"}]}", 5).is_err());
    }
}
