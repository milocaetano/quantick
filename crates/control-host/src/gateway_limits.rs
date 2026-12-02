//! The local gateway's limits for one run, and the reviewed hard ceilings
//! they are checked against before access turns on.

use std::time::Duration;

use quantick_control::limits::{
    CONTROL_HANDSHAKE_TIMEOUT_MS, CONTROL_MAX_CONNECTIONS, CONTROL_MAX_IN_FLIGHT_PER_CONNECTION,
    CONTROL_REQUEST_QUEUE_CAPACITY, CONTROL_REQUEST_TIMEOUT_MS,
};

/// What one run of the gateway allows: queue depth, connections, requests
/// in flight per connection, and how long a handshake and a request may take.
#[derive(Clone, Copy, Debug)]
pub struct GatewayLimits {
    pub request_queue_capacity: usize,
    pub max_connections: usize,
    pub max_in_flight_per_connection: usize,
    pub handshake_timeout: Duration,
    pub request_timeout: Duration,
}

impl Default for GatewayLimits {
    /// The reviewed hard limits themselves.
    fn default() -> Self {
        Self {
            request_queue_capacity: CONTROL_REQUEST_QUEUE_CAPACITY,
            max_connections: CONTROL_MAX_CONNECTIONS,
            max_in_flight_per_connection: CONTROL_MAX_IN_FLIGHT_PER_CONNECTION,
            handshake_timeout: Duration::from_millis(CONTROL_HANDSHAKE_TIMEOUT_MS),
            request_timeout: Duration::from_millis(CONTROL_REQUEST_TIMEOUT_MS),
        }
    }
}

impl GatewayLimits {
    /// Refuse a limit of zero or one above its reviewed ceiling.
    pub fn validate(&self) -> Result<(), &'static str> {
        let handshake_timeout_limit = Duration::from_millis(CONTROL_HANDSHAKE_TIMEOUT_MS);
        let request_timeout_limit = Duration::from_millis(CONTROL_REQUEST_TIMEOUT_MS);
        if self.request_queue_capacity == 0
            || self.request_queue_capacity > CONTROL_REQUEST_QUEUE_CAPACITY
            || self.max_connections == 0
            || self.max_connections > CONTROL_MAX_CONNECTIONS
            || self.max_in_flight_per_connection == 0
            || self.max_in_flight_per_connection > CONTROL_MAX_IN_FLIGHT_PER_CONNECTION
            || self.handshake_timeout.is_zero()
            || self.handshake_timeout > handshake_timeout_limit
            // Sub-millisecond is zero once advertised in milliseconds, and the
            // handshake would refuse the grant's limits.
            || self.request_timeout.as_millis() == 0
            || self.request_timeout > request_timeout_limit
        {
            return Err("Local gateway limits are invalid; access remains off.");
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "gateway_limits_tests.rs"]
mod tests;
