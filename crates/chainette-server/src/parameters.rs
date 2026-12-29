use chainette::Timestamp;

/// The parameters of a request, which correspond to the options of the command.
#[derive(Debug, Default)]
pub struct Parameters {
    pub as_of: Option<Timestamp>,
    pub max_comparisons: Option<u64>,
    pub skip_invalid: bool,
    pub events: Vec<String>,
    pub rule: Option<String>,
    pub silent: Option<String>,
    pub result: Option<String>,
}

impl Parameters {
    /// Reads the query of a URL. `explains` accepts the parameters that select explanations.
    pub fn read(query: Option<&str>, explains: bool, limit: u64) -> Result<Self, String> {
        let mut read = Self::default();
        let mut names = Vec::new();
        for part in query.unwrap_or_default().split('&') {
            if part.is_empty() {
                continue;
            }
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            let (name, value) = (decoded(name)?, decoded(value)?);
            let failed = |problem: &str| format!("`{name}={value}`: {problem}");
            match name.as_str() {
                "as_of" => {
                    let time = value.parse::<Timestamp>();
                    read.as_of = Some(time.map_err(|error| failed(&error.to_string()))?);
                }
                "max_comparisons" => {
                    let number: Option<u64> = value.parse().ok();
                    let number = number.ok_or_else(|| failed("expected a whole number"))?;
                    if number > limit {
                        return Err(failed(&format!("the limit of the service is {limit}")));
                    }
                    read.max_comparisons = Some(number);
                }
                "skip_invalid" => {
                    let flag = value.parse();
                    read.skip_invalid = flag.map_err(|_| failed("expected `true` or `false`"))?;
                }
                "event" if explains => {
                    read.events.push(value);
                    continue;
                }
                "rule" if explains => read.rule = Some(value),
                "silent" if explains => read.silent = Some(value),
                "result" if explains => read.result = Some(value),
                _ => return Err(format!("unknown parameter `{name}`")),
            }
            if names.contains(&name) {
                return Err(format!("the parameter `{name}` is given twice"));
            }
            names.push(name);
        }
        read.check_result()?;
        Ok(read)
    }

    /// The id of a result determines the rule and the events.
    fn check_result(&self) -> Result<(), String> {
        let others = [
            ("rule", self.rule.is_some()),
            ("silent", self.silent.is_some()),
            ("event", !self.events.is_empty()),
        ];
        match others.into_iter().find(|(_, is_given)| *is_given) {
            Some((other, _)) if self.result.is_some() => {
                Err(format!("`result` cannot be combined with `{other}`"))
            }
            _ => Ok(()),
        }
    }
}

/// Decodes a name or a value of a form (`application/x-www-form-urlencoded`), in which `+` is
/// a space.
fn decoded(text: &str) -> Result<String, String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, others @ ..] = rest {
        rest = others;
        match first {
            b'+' => bytes.push(b' '),
            b'%' => {
                let digits = others.first_chunk::<2>().and_then(|digits| {
                    let [high, low] = digits.map(|digit| char::from(digit).to_digit(16));
                    u8::try_from(high? * 16 + low?).ok()
                });
                let byte = digits.ok_or_else(|| {
                    format!("`{text}`: `%` is not followed by two hexadecimal digits")
                })?;
                bytes.push(byte);
                rest = &others[2..];
            }
            _ => bytes.push(*first),
        }
    }
    String::from_utf8(bytes).map_err(|_| format!("`{text}` is not UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_are_decoded() {
        let read = |query| Parameters::read(Some(query), true, 10);
        let all = read(
            "as_of=2026-01-05T19%3A00%3A00%2B09:00&max_comparisons=10&skip_invalid=true&\
             event=a%23b%2bc&&event=d+e&rule=%EA%B0%80&silent=",
        )
        .unwrap();
        assert_eq!(all.as_of.unwrap().to_string(), "2026-01-05T10:00:00Z");
        assert_eq!((all.max_comparisons, all.skip_invalid), (Some(10), true));
        assert_eq!(all.events, ["a#b+c", "d e"]);
        assert_eq!(
            (all.rule.as_deref(), all.silent.as_deref()),
            (Some("가"), Some(""))
        );
        assert_eq!(read("result=r%23e").unwrap().result.as_deref(), Some("r#e"));
        assert!(Parameters::read(None, false, 1).is_ok());
    }

    #[test]
    fn invalid_parameters_are_errors() {
        for (query, error) in [
            (
                "as_of=1",
                "`as_of=1`: expected a time with an offset, such as 2026-01-05T10:00:00Z",
            ),
            (
                "max_comparisons=x",
                "`max_comparisons=x`: expected a whole number",
            ),
            (
                "max_comparisons=11",
                "`max_comparisons=11`: the limit of the service is 10",
            ),
            (
                "skip_invalid",
                "`skip_invalid=`: expected `true` or `false`",
            ),
            ("rule=a&rule=a", "the parameter `rule` is given twice"),
            ("color=a", "unknown parameter `color`"),
            (
                "rule=%2",
                "`%2`: `%` is not followed by two hexadecimal digits",
            ),
            (
                "rule=%+1",
                "`%+1`: `%` is not followed by two hexadecimal digits",
            ),
            ("rule=%FF", "`%FF` is not UTF-8"),
            (
                "result=a&event=b",
                "`result` cannot be combined with `event`",
            ),
            ("result=a&rule=b", "`result` cannot be combined with `rule`"),
            (
                "result=a&silent=b",
                "`result` cannot be combined with `silent`",
            ),
        ] {
            assert_eq!(Parameters::read(Some(query), true, 10).unwrap_err(), error);
        }
        let error = Parameters::read(Some("rule=a"), false, 10).unwrap_err();
        assert_eq!(error, "unknown parameter `rule`");
    }
}
