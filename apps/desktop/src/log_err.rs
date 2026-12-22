#[macro_export]
macro_rules! log_err {
    ($result:expr $(,)?) => {
        match $result {
            Ok(value) => Some(value),
            Err(error) => {
                ::tracing::error!(%error);
                None
            }
        }
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn log_err_logs_each_failure_at_its_own_call_site() {
        let (dispatch, errors) = crate::telemetry::captured_errors();
        let values = tracing::dispatcher::with_default(&dispatch, || {
            [
                crate::log_err!(Err::<u8, _>("the stop failed")),
                crate::log_err!(Err::<u8, _>("the stop failed")),
                crate::log_err!(Ok::<u8, &str>(7)),
            ]
        });

        assert_eq!(values, [None, None, Some(7)]);
        let errors = errors.lock().unwrap();
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].field("error"), Some("the stop failed"));
        assert!(
            errors[0]
                .location
                .starts_with("desktop_gpui::log_err::tests:")
        );
        assert_ne!(errors[0].location, errors[1].location);
    }
}
