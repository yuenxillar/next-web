/// The identifiers the default configuration uses for its singletons.
pub struct StateMachineSystemConstants;

impl StateMachineSystemConstants {
    /// Default singleton id for state machine.
    pub const DEFAULT_ID_STATEMACHINE: &str = "stateMachine";

    /// Default singleton id for state machine factory.
    pub const DEFAULT_ID_STATEMACHINEFACTORY: &str = "stateMachineFactory";

    /// Default singleton id for state machine event publisher.
    pub const DEFAULT_ID_EVENT_PUBLISHER: &str = "stateMachineEventPublisher";

    /// State machine id key for headers and variables
    pub const STATEMACHINE_IDENTIFIER: &str = "_sm_id_";

    /// Constant storing errors in a reactor context
    pub const REACTOR_CONTEXT_ERRORS: &str = "stateMachineErrors";
}
