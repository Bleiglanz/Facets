//! Unit tests of `error`.

use super::*;

#[test]
fn every_kind_has_its_status_and_a_message_for_people() {
    let cases = [
        (AppError::Unauthorized, 401, "Not signed in"),
        (
            AppError::Forbidden,
            403,
            "You don't have permission to do that",
        ),
        (AppError::NotFound, 404, "Not found"),
        (
            AppError::Rule("move would create a cycle".into()),
            422,
            "Move would create a cycle",
        ),
        (
            AppError::Conflict("This name is already taken".into()),
            409,
            "This name is already taken",
        ),
        (
            AppError::BadRequest("unknown access level".into()),
            400,
            "Unknown access level",
        ),
        (
            AppError::TooManyRequests,
            429,
            "Too many attempts, try again later",
        ),
        (
            AppError::TooLarge("The file is larger than the limit of 25.0 MB".into()),
            413,
            "The file is larger than the limit of 25.0 MB",
        ),
        (
            AppError::Busy,
            503,
            "The server is busy, try again in a moment",
        ),
        // The cause of an internal error is for the log only.
        (
            AppError::internal("connection refused at 10.0.0.5:5432"),
            500,
            "Something went wrong",
        ),
        (
            AppError::from(anyhow::anyhow!("secret detail")),
            500,
            "Something went wrong",
        ),
    ];
    for (e, status, message) in cases {
        assert_eq!(e.status().as_u16(), status, "{e:?}");
        assert_eq!(e.message(), message, "{e:?}");
        let res = e.into_response();
        assert_eq!(res.status().as_u16(), status);
        let marker = res
            .extensions()
            .get::<ErrorMarker>()
            .expect("the marker for the error page");
        assert_eq!(
            (marker.status.as_u16(), marker.message.as_str()),
            (status, message)
        );
    }
}

#[test]
fn sqlstate_to_http_status() {
    let cases: [(Option<&str>, Option<u16>, &str); 22] = [
        // What the database's own checks raise.
        (
            Some("42501"),
            Some(403),
            "insufficient_privilege: deny() and row level security",
        ),
        (Some("P0001"), Some(422), "raise exception: a rule"),
        (Some("P0002"), Some(404), "no_data_found"),
        (Some("23505"), Some(409), "unique_violation"),
        // lock_timeout ran out: trying again helps.
        (Some("55P03"), Some(503), "lock_not_available"),
        // Class 22, data exception: the caller's input.
        (
            Some("22P02"),
            Some(400),
            "invalid_text_representation (a bad uuid)",
        ),
        (Some("22003"), Some(400), "numeric_value_out_of_range"),
        (Some("22007"), Some(400), "invalid_datetime_format"),
        (Some("22008"), Some(400), "datetime_field_overflow"),
        (Some("22001"), Some(400), "string_data_right_truncation"),
        (Some("22012"), Some(400), "division_by_zero"),
        // Everything else is the server's problem.
        (Some("23503"), None, "foreign_key_violation"),
        (Some("23502"), None, "not_null_violation"),
        (Some("23514"), None, "check_violation"),
        (Some("40001"), None, "serialization_failure"),
        (Some("40P01"), None, "deadlock_detected"),
        (Some("42P01"), None, "undefined_table"),
        (Some("42601"), None, "syntax_error"),
        (Some("57014"), None, "query_canceled (statement_timeout)"),
        (Some("08006"), None, "connection_failure"),
        (Some("53300"), None, "too_many_connections"),
        (None, None, "no code at all"),
    ];
    for (code, status, what) in cases {
        let got = from_sqlstate(code, "the database's message", None);
        assert_eq!(
            got.as_ref().map(|e| e.status().as_u16()),
            status,
            "{code:?} {what}"
        );
    }
    // Codes that only resemble a known one.
    for code in [
        "", "22", "2200", "220001", "P001", "p0001", "42501 ", "55p03", "XX000", "22P02x",
    ] {
        assert!(from_sqlstate(Some(code), "m", None).is_none(), "{code:?}");
    }
    // The messages: a rule is shown capitalised, invalid input as it is, a conflict by
    // its constraint, and the others say nothing of the database.
    assert!(
        matches!(from_sqlstate(Some("P0001"), "a reply cannot be replied to", None), Some(AppError::Rule(m)) if m == "A reply cannot be replied to")
    );
    assert!(
        matches!(from_sqlstate(Some("P0001"), "", None), Some(AppError::Rule(m)) if m == "That is not allowed")
    );
    assert!(
        matches!(from_sqlstate(Some("22P02"), "invalid input syntax for type uuid: \"x\"", None), Some(AppError::BadRequest(m)) if m.contains("uuid"))
    );
    assert!(
        matches!(from_sqlstate(Some("23505"), "duplicate key", Some("column_def_name")), Some(AppError::Conflict(m)) if m == "A column with this name already exists")
    );
    assert!(
        matches!(from_sqlstate(Some("23505"), "duplicate key", Some("principal_name_key")), Some(AppError::Conflict(m)) if m == "This name is already taken")
    );
    assert!(
        matches!(from_sqlstate(Some("23505"), "duplicate key value violates \"secret_idx\"", Some("secret_idx")), Some(AppError::Conflict(m)) if m == "This already exists")
    );
    assert!(
        matches!(from_sqlstate(Some("23505"), "x", None), Some(AppError::Conflict(m)) if m == "This already exists")
    );
    assert_eq!(
        from_sqlstate(Some("42501"), "permission denied for table object", None)
            .unwrap()
            .message(),
        "You don't have permission to do that"
    );
}

#[test]
fn errors_that_are_not_from_a_statement() {
    use crate::db::AppError as E;
    assert!(matches!(E::from(sqlx::Error::RowNotFound), E::NotFound));
    assert!(matches!(E::from(sqlx::Error::PoolTimedOut), E::Busy));
    assert!(matches!(E::from(sqlx::Error::PoolClosed), E::Internal(_)));
    assert!(matches!(
        E::from(sqlx::Error::WorkerCrashed),
        E::Internal(_)
    ));
}

#[test]
fn rule_messages_are_presentable() {
    assert_eq!(
        presentable("move would create a cycle"),
        "Move would create a cycle"
    );
    assert_eq!(presentable("Already fine."), "Already fine.");
    assert_eq!(presentable("ärger"), "Ärger");
    assert_eq!(presentable("ß"), "SS");
    assert_eq!(presentable("1 state"), "1 state");
    assert_eq!(presentable(""), "That is not allowed");
}
