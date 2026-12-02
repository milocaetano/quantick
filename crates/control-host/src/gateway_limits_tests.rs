//! The reviewed hard ceilings, each refused one past and at zero.

mod gateway_tests {
    use super::super::*;

    #[test]
    fn gateway_options_cannot_exceed_reviewed_hard_limits() {
        assert!(GatewayLimits::default().validate().is_ok());

        let mut options = GatewayLimits {
            request_queue_capacity: CONTROL_REQUEST_QUEUE_CAPACITY + 1,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            request_queue_capacity: 0,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            max_connections: CONTROL_MAX_CONNECTIONS + 1,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            max_connections: 0,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            max_in_flight_per_connection: CONTROL_MAX_IN_FLIGHT_PER_CONNECTION + 1,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            max_in_flight_per_connection: 0,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            handshake_timeout: Duration::from_millis(CONTROL_HANDSHAKE_TIMEOUT_MS + 1),
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            handshake_timeout: Duration::ZERO,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            request_timeout: Duration::from_millis(CONTROL_REQUEST_TIMEOUT_MS + 1),
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());

        options = GatewayLimits {
            request_timeout: Duration::ZERO,
            ..GatewayLimits::default()
        };
        assert!(options.validate().is_err());
    }
}
