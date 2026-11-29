Feature: Typed extension setup and confidential endpoint bindings

  The setup planner, executor, and readiness rules are exercised together
  against the synthetic tool manifest installed by the test fixture.

  Scenario: A mixed submission stores each field and reports readiness
    Given an installed tool that declares one credential and two endpoints
    When the user submits the credential and the required endpoint
    Then each submitted field reports a stored outcome
    And the setup snapshot reports readiness
    And the optional endpoint may remain missing

  Scenario: A missing required endpoint keeps the extension unready
    Given an installed tool that declares one credential and two endpoints
    When the user submits only the credential
    Then the snapshot reports the required endpoint as missing
    And the extension is not activated

  Scenario: A refused write reports a partial result
    Given an installed tool that declares one credential and two endpoints
    And the endpoint store refuses every write
    When the user submits the credential and the required endpoint
    Then the endpoint outcome is indeterminate
    And the later credential effect is skipped
    And the extension is not activated
    And the submission does not report success

  Scenario: A committed write with a lost acknowledgement is indeterminate
    Given an installed tool that declares one credential and two endpoints
    And the endpoint store commits but loses the acknowledgement
    When the user submits the required endpoint
    Then the endpoint is stored but reported indeterminate
    And the extension is not activated
    And the submission does not report success

  Scenario: A committed field remains when a later write is unacknowledged
    Given an installed tool that declares one credential and two endpoints
    And the endpoint store refuses every write
    When the user submits the credential and then the required endpoint
    Then the credential outcome is stored
    And the endpoint outcome is indeterminate
    And the submission does not report success

  Scenario: A rejected submission writes nothing
    Given an installed tool that declares one credential and two endpoints
    When the user submits an endpoint that is not HTTPS
    Then the submission is rejected with the insecure-scheme category
    And the credential store holds no value

  Scenario: An optional corrupt endpoint blocks readiness
    Given an installed tool that declares one credential and two endpoints
    When the user stores the credential and the optional endpoint
    And the optional endpoint's stored record is damaged
    Then the optional endpoint reports a corrupt state
    And the setup snapshot is not ready