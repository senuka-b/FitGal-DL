//! Reading a download response: what it means and whether the size is right.
//!
//! Everything here is a pure function of headers and numbers, so it is tested
//! without a network or a disk. The engine (`download_once`) calls
//! [`plan_response`] once per attempt, then [`agreed_total`] and
//! [`check_length`] to verify the size.

use crate::error::DownloadError;

use super::FetchResponse;

/// The two numbers from a `Content-Range` header that the engine uses.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ContentRange {
    /// Where the body starts. `None` for the `bytes */total` form of a 416.
    pub start: Option<u64>,
    /// The whole file's size. `None` when the server wrote `*`.
    pub total: Option<u64>,
}

/// Parses `bytes 4-9/10`, `bytes */10` or `bytes 4-9/*`.
///
/// The range end (`9`) must be a number but is thrown away: the host reports
/// it wrongly, so only the start and the total are trusted. Anything that
/// does not fit the shape gives `None`.
pub(crate) fn parse_content_range(value: &str) -> Option<ContentRange> {
    let rest: &str = value.strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;

    let start: Option<u64> = if range == "*" {
        None
    } else {
        let (start, end) = range.split_once('-')?;
        end.parse::<u64>().ok()?;
        Some(start.parse::<u64>().ok()?)
    };
    let total: Option<u64> = if total == "*" {
        None
    } else {
        Some(total.parse::<u64>().ok()?)
    };
    Some(ContentRange { start, total })
}

/// What to do with a response, decided from its headers alone.
#[derive(Debug)]
pub(crate) enum ResponsePlan {
    /// `206` at our start: append the body to the `.part` file.
    Append { total: Option<u64> },
    /// `200`: empty the `.part` file and write from byte 0.
    WriteFromStart { total: Option<u64> },
    /// `416` whose total equals the `.part` length: go straight to verification.
    AlreadyComplete { total: u64 },
    /// A `206` for another start, or a `416` with another or no total:
    /// empty the `.part` file and ask again from byte 0.
    RestartFromZero,
    /// Give up on this attempt with this error.
    Fail(DownloadError),
}

/// Decides what a response means, given how many bytes are already on disk.
///
/// The checks run in this order: a removed file, an HTML page, then the
/// status code.
pub(crate) fn plan_response(response: &FetchResponse, part_len: u64) -> ResponsePlan {
    let status: u16 = response.status;
    if matches!(status, 404 | 410) {
        return ResponsePlan::Fail(DownloadError::FileRemoved);
    }
    if matches!(status, 200 | 206) && is_html(response.content_type.as_deref()) {
        return ResponsePlan::Fail(DownloadError::UnexpectedBody);
    }

    let range: Option<ContentRange> = response
        .content_range
        .as_deref()
        .and_then(parse_content_range);

    match status {
        206 => match range {
            Some(ContentRange {
                start: Some(start),
                total,
            }) if start == part_len => ResponsePlan::Append { total },
            _ => ResponsePlan::RestartFromZero,
        },
        200 => ResponsePlan::WriteFromStart {
            total: range
                .and_then(|range| range.total)
                .or(response.content_length),
        },
        416 => match range.and_then(|range| range.total) {
            Some(total) if total == part_len => ResponsePlan::AlreadyComplete { total },
            _ => ResponsePlan::RestartFromZero,
        },
        other => ResponsePlan::Fail(DownloadError::HttpStatus(other)),
    }
}

/// True if the `Content-Type` media type is `text/html` (parameters such as
/// `charset` are ignored, the case does not matter).
fn is_html(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("text/html"))
}

/// The total to verify against: what an earlier attempt learned (`known`)
/// and what this response reported must agree if both exist.
pub(crate) fn agreed_total(
    known: Option<u64>,
    reported: Option<u64>,
) -> Result<Option<u64>, DownloadError> {
    match (known, reported) {
        (Some(expected), Some(actual)) if expected != actual => {
            Err(DownloadError::SizeMismatch { expected, actual })
        }
        (known, reported) => Ok(known.or(reported)),
    }
}

/// The final length check. Returns the verified size, or `Incomplete` (too
/// short, retryable) or `SizeMismatch` (too long). With no total to check
/// against, the length is accepted as it is.
pub(crate) fn check_length(len: u64, total: Option<u64>) -> Result<u64, DownloadError> {
    match total {
        None => Ok(len),
        Some(expected) if len == expected => Ok(len),
        Some(expected) if len < expected => Err(DownloadError::Incomplete {
            expected,
            actual: len,
        }),
        Some(expected) => Err(DownloadError::SizeMismatch {
            expected,
            actual: len,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A response with the given headers and an empty body.
    fn response(
        status: u16,
        content_length: Option<u64>,
        content_range: Option<&str>,
        content_type: Option<&str>,
    ) -> FetchResponse {
        FetchResponse {
            status,
            content_length,
            content_range: content_range.map(str::to_string),
            content_type: content_type.map(str::to_string),
            body: Box::pin(futures::stream::empty()),
        }
    }

    /// A response with only a status and a `Content-Range`.
    fn ranged(status: u16, content_range: Option<&str>) -> FetchResponse {
        response(status, None, content_range, None)
    }

    #[test]
    fn parses_a_byte_range_with_total() {
        assert_eq!(
            parse_content_range("bytes 4-9/10"),
            Some(ContentRange {
                start: Some(4),
                total: Some(10)
            })
        );
    }

    #[test]
    fn parses_an_unsatisfied_range() {
        assert_eq!(
            parse_content_range("bytes */10"),
            Some(ContentRange {
                start: None,
                total: Some(10)
            })
        );
    }

    #[test]
    fn parses_an_unknown_total() {
        assert_eq!(
            parse_content_range("bytes 4-9/*"),
            Some(ContentRange {
                start: Some(4),
                total: None
            })
        );
    }

    #[test]
    fn rejects_garbage() {
        for value in [
            "",
            "bytes",
            "bytes x-9/10",
            "items 0-9/10",
            "bytes 4-9/ten",
            "bytes 4-9",
        ] {
            assert_eq!(parse_content_range(value), None, "{value:?}");
        }
    }

    #[test]
    fn partial_content_at_our_start_appends() {
        let plan = plan_response(&ranged(206, Some("bytes 4-9/10")), 4);
        assert!(matches!(plan, ResponsePlan::Append { total: Some(10) }));
    }

    #[test]
    fn partial_content_with_a_wrong_end_still_appends() {
        let plan = plan_response(&ranged(206, Some("bytes 4-99999/10")), 4);
        assert!(matches!(plan, ResponsePlan::Append { total: Some(10) }));
    }

    #[test]
    fn partial_content_at_another_start_restarts() {
        let plan = plan_response(&ranged(206, Some("bytes 0-9/10")), 4);
        assert!(matches!(plan, ResponsePlan::RestartFromZero));
        let plan = plan_response(&ranged(206, None), 4);
        assert!(matches!(plan, ResponsePlan::RestartFromZero));
    }

    #[test]
    fn full_response_writes_from_start() {
        let plan = plan_response(&response(200, Some(10), None, None), 4);
        assert!(matches!(
            plan,
            ResponsePlan::WriteFromStart { total: Some(10) }
        ));
    }

    #[test]
    fn unsatisfiable_range_with_our_length_is_complete() {
        let plan = plan_response(&ranged(416, Some("bytes */10")), 10);
        assert!(matches!(plan, ResponsePlan::AlreadyComplete { total: 10 }));
    }

    #[test]
    fn unsatisfiable_range_with_another_total_restarts() {
        let plan = plan_response(&ranged(416, Some("bytes */12")), 10);
        assert!(matches!(plan, ResponsePlan::RestartFromZero));
        let plan = plan_response(&ranged(416, None), 10);
        assert!(matches!(plan, ResponsePlan::RestartFromZero));
    }

    #[test]
    fn gone_statuses_mean_file_removed() {
        for status in [404, 410] {
            let plan = plan_response(&ranged(status, None), 0);
            assert!(matches!(
                plan,
                ResponsePlan::Fail(DownloadError::FileRemoved)
            ));
        }
    }

    #[test]
    fn other_statuses_are_http_status_errors() {
        for status in [403, 429, 500, 503] {
            let plan = plan_response(&ranged(status, None), 0);
            assert!(
                matches!(plan, ResponsePlan::Fail(DownloadError::HttpStatus(s)) if s == status),
                "status {status}"
            );
        }
    }

    #[test]
    fn html_on_200_or_206_is_unexpected_body() {
        let html = Some("text/html; charset=utf-8");
        for status in [200, 206] {
            let plan = plan_response(&response(status, None, Some("bytes 0-9/10"), html), 0);
            assert!(matches!(
                plan,
                ResponsePlan::Fail(DownloadError::UnexpectedBody)
            ));
        }
        let plan = plan_response(&response(200, None, None, Some("TEXT/HTML")), 0);
        assert!(matches!(
            plan,
            ResponsePlan::Fail(DownloadError::UnexpectedBody)
        ));
        let plan = plan_response(
            &response(200, Some(10), None, Some("application/octet-stream")),
            0,
        );
        assert!(matches!(
            plan,
            ResponsePlan::WriteFromStart { total: Some(10) }
        ));
    }

    #[test]
    fn agreed_total_rules() {
        assert!(matches!(agreed_total(None, None), Ok(None)));
        assert!(matches!(agreed_total(Some(10), None), Ok(Some(10))));
        assert!(matches!(agreed_total(None, Some(10)), Ok(Some(10))));
        assert!(matches!(agreed_total(Some(10), Some(10)), Ok(Some(10))));
        assert!(matches!(
            agreed_total(Some(10), Some(20)),
            Err(DownloadError::SizeMismatch {
                expected: 10,
                actual: 20
            })
        ));
    }

    #[test]
    fn check_length_rules() {
        assert!(matches!(check_length(10, Some(10)), Ok(10)));
        assert!(matches!(
            check_length(4, Some(10)),
            Err(DownloadError::Incomplete {
                expected: 10,
                actual: 4
            })
        ));
        assert!(matches!(
            check_length(12, Some(10)),
            Err(DownloadError::SizeMismatch {
                expected: 10,
                actual: 12
            })
        ));
        assert!(matches!(check_length(7, None), Ok(7)));
    }
}
