//! Reader for recorded calls between services.

use std::collections::{BTreeMap, HashMap, HashSet};

/// The calls of one recording, divided into periods.
pub struct Calls {
    /// The delays between a caller and a called service.
    pub delays: BTreeMap<(String, String), Delays>,
    /// The number of failed calls to each service.
    pub failures: BTreeMap<String, Vec<Option<f64>>>,
    /// The calls to each service in the order of their times. A call that failed because of a
    /// further call is not included.
    pub received: BTreeMap<String, Vec<Call>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    /// The milliseconds since the start of the recording.
    pub at: i64,
    pub has_failed: bool,
}

/// The time in seconds that the caller measured minus the time that the called service measured.
#[derive(Default)]
pub struct Delays {
    pub medians: Vec<Option<f64>>,
    pub percentiles: Vec<Option<f64>>,
}

struct Span<'a> {
    id: &'a str,
    parent: &'a str,
    service: &'a str,
    operation: &'a str,
    /// The milliseconds since the start of the recording.
    at: i64,
    period: usize,
    seconds: f64,
    status: u32,
}

impl Span<'_> {
    /// Numbers up to 16 are status codes of gRPC, and larger numbers are status codes of HTTP. A
    /// rejected request, such as 404, is a failure, because only an increase becomes an event.
    fn has_failed(&self) -> bool {
        matches!(self.status, 1..=16 | 400..)
    }

    /// The span of a failed gRPC call can be the span of the caller. The name of the operation,
    /// such as `/shop.MailService/Send`, contains the called service.
    fn called_service(&self) -> &str {
        let operation = self.operation.trim_start_matches('/').split_once('/');
        match operation {
            Some((service, _)) if self.status <= 16 => {
                service.rsplit('.').next().unwrap_or(service)
            }
            _ => self.service,
        }
    }
}

/// Reads the calls of a recording that starts at `start`, in seconds.
pub fn calls(text: &str, start: i64, period: i64) -> Result<Calls, String> {
    let spans = spans(text, start, period)?;
    let periods = spans.iter().map(|span| span.period + 1).max().unwrap_or(0);
    let by_id: HashMap<&str, &Span> = spans.iter().map(|span| (span.id, span)).collect();
    let failed = spans.iter().filter(|span| span.has_failed());
    let failed_callers: HashSet<&str> = failed.map(|span| span.parent).collect();

    let mut delays: BTreeMap<(&str, &str), Vec<Vec<f64>>> = BTreeMap::new();
    let mut failures = BTreeMap::new();
    let mut received: BTreeMap<String, Vec<Call>> = BTreeMap::new();
    for span in &spans {
        let caller = by_id.get(span.parent);
        let is_first_failure = span.has_failed() && !failed_callers.contains(span.id);
        let is_internal = caller.is_some_and(|caller| caller.service == span.service);
        if is_first_failure || !(span.has_failed() || is_internal) {
            let service = if is_first_failure {
                span.called_service()
            } else {
                span.service
            };
            let calls = received.entry(service.to_ascii_lowercase()).or_default();
            calls.push(Call {
                at: span.at,
                has_failed: is_first_failure,
            });
        }
        if let Some(caller) = caller.filter(|caller| caller.service != span.service) {
            let calls = delays.entry((caller.service, span.service));
            let calls = calls.or_insert_with(|| vec![Vec::new(); periods]);
            calls[span.period].push(caller.seconds - span.seconds);
        }
        if is_first_failure {
            let service = span.called_service().to_ascii_lowercase();
            let counts = failures.entry(service);
            let counts: &mut Vec<_> = counts.or_insert_with(|| vec![Some(0.0); periods]);
            counts[span.period] = counts[span.period].map(|count| count + 1.0);
        }
    }
    let delays = delays.into_iter().map(|((caller, callee), periods)| {
        let mut delays = Delays::default();
        for mut calls in periods {
            calls.sort_by(f64::total_cmp);
            delays.medians.push(percentile(&calls, 50));
            delays.percentiles.push(percentile(&calls, 90));
        }
        ((caller.to_owned(), callee.to_owned()), delays)
    });
    for calls in received.values_mut() {
        calls.sort_by_key(|call| call.at);
    }
    Ok(Calls {
        delays: delays.collect(),
        failures,
        received,
    })
}

/// Returns the value at the given percentage of the sorted values.
pub fn percentile(sorted: &[f64], percentage: usize) -> Option<f64> {
    let last = sorted.len().checked_sub(1)?;
    Some(sorted[last * percentage / 100])
}

fn spans(text: &str, start: i64, period: i64) -> Result<Vec<Span<'_>>, String> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let column = |name: &str| {
        let column = header.iter().position(|column| *column == name);
        column.ok_or_else(|| format!("the column `{name}` is missing"))
    };
    let [id, parent, service, operation, at, duration, status] = [
        column("spanID")?,
        column("parentSpanID")?,
        column("serviceName")?,
        column("operationName")?,
        column("startTimeMillis")?,
        column("duration")?,
        column("statusCode")?,
    ];
    let mut spans = Vec::new();
    for (index, line) in lines.enumerate() {
        let row: Vec<&str> = line.split(',').collect();
        if row.len() != header.len() {
            return Err(format!("row {} is not valid", index + 1));
        }
        let (Ok(at), Ok(duration)) = (row[at].parse::<f64>(), row[duration].parse::<f64>()) else {
            continue;
        };
        #[allow(clippy::cast_possible_truncation)]
        let at = at as i64 - start * 1000;
        let Ok(period) = usize::try_from(at.div_euclid(period * 1000)) else {
            continue;
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        spans.push(Span {
            id: row[id],
            parent: row[parent],
            service: row[service],
            operation: row[operation],
            at,
            period,
            seconds: duration / 1e6,
            status: row[status].parse::<f64>().unwrap_or(0.0) as u32,
        });
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "time,traceID,spanID,serviceName,methodName,operationName,\
                          startTimeMillis,startTime,duration,statusCode,parentSpanID\n";

    /// Each span has an id, a service, an operation, a start in seconds, a duration in
    /// milliseconds, a status code and a parent.
    fn read(spans: &[(&str, &str, &str, i64, i64, &str, &str)]) -> Calls {
        let rows = spans
            .iter()
            .map(|(id, service, operation, at, ms, status, parent)| {
                let (at, us) = ((100 + at) * 1000, ms * 1000);
                format!(",,{id},{service},,{operation},{at},,{us},{status},{parent}\n")
            });
        let text = format!("{HEADER}{}", rows.collect::<String>());
        calls(&text, 100, 15).unwrap()
    }

    #[test]
    fn a_delay_is_the_difference_between_caller_and_called_service() {
        let calls = read(&[
            ("a", "web", "get", 31, 50, "200", ""),
            ("b", "web", "get", 31, 40, "200", "a"),
            ("c", "shop", "get", 31, 10, "200", "b"),
            ("d", "shop", "get", 32, 20, "200", "b"),
            ("e", "shop", "get", -1, 1, "200", "b"),
            ("f", "shop", "get", 2, 1, "200", "missing"),
        ]);
        let pair = ("web".to_owned(), "shop".to_owned());
        assert_eq!(calls.delays.keys().collect::<Vec<_>>(), [&pair]);
        let delays = &calls.delays[&pair];
        let rounded = |values: &[Option<f64>]| {
            let values = values
                .iter()
                .map(|value| value.map(|value| (value * 1e3).round()));
            values.collect::<Vec<_>>()
        };
        assert_eq!(rounded(&delays.medians), [None, None, Some(20.0)]);
        assert_eq!(rounded(&delays.percentiles), [None, None, Some(20.0)]);
        assert!(calls.failures.is_empty());
    }

    #[test]
    fn a_failure_belongs_to_the_service_that_failed_first() {
        let calls = read(&[
            ("a", "web", "/shop.Web/Get", 0, 9, "2", ""),
            ("b", "web", "shop.MailService/Send", 0, 9, "13.0", "a"),
            ("c", "bank", "pay", 16, 9, "503", "d"),
            ("d", "shop", "order", 16, 9, "500", ""),
            ("e", "shop", "order", 16, 9, "404", ""),
            ("g", "shop", "order", 16, 9, "302", ""),
            ("f", "shop", "order", 31, 9, "", ""),
        ]);
        let expected = [
            ("bank".to_owned(), vec![Some(0.0), Some(1.0), Some(0.0)]),
            (
                "mailservice".to_owned(),
                vec![Some(1.0), Some(0.0), Some(0.0)],
            ),
            ("shop".to_owned(), vec![Some(0.0), Some(1.0), Some(0.0)]),
        ];
        assert_eq!(calls.failures, BTreeMap::from(expected));
    }

    #[test]
    fn the_calls_to_a_service_are_in_the_order_of_their_times() {
        let calls = read(&[
            ("a", "web", "get", 9, 9, "500", ""),
            ("b", "Shop", "get", 8, 9, "503", "a"),
            ("c", "shop", "get", 2, 9, "200", ""),
            ("d", "shop", "read", 3, 9, "200", "c"),
        ]);
        let call = |at, has_failed| Call { at, has_failed };
        let expected = [("shop".to_owned(), vec![call(2000, false), call(8000, true)])];
        assert_eq!(calls.received, BTreeMap::from(expected));
    }

    #[test]
    fn a_file_without_a_column_or_with_incomplete_rows_is_an_error() {
        assert!(calls("spanID\na\n", 0, 15).is_err());
        assert!(calls(&format!("{HEADER}a,b\n"), 0, 15).is_err());
        assert!(calls(HEADER, 0, 15).unwrap().delays.is_empty());
    }
}
