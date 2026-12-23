# transit-tracker Specification

## Purpose

A fullscreen app for the pi-home display with two alternating screens: live CTA train arrivals for one configured station and Metra departures for one configured stop, each with the active service alerts for its lines.

## ADDED Requirements

### Requirement: CTA arrivals for the configured station
The app SHALL show upcoming train arrivals for the single station configured by its CTA station id, each row giving the line, the direction or destination, and the minutes until arrival, ordered by line and direction and then by soonest arrival. It SHALL show at most the configured number of arrivals per line and direction, defaulting to 2.

#### Scenario: Arrivals listed
- **WHEN** the API returns arrivals for the station
- **THEN** each arrival appears as a row with its line, destination and minutes away, soonest first within its line and direction

#### Scenario: Arrival limit
- **WHEN** the API returns four arrivals for the same line and direction and the limit is 2
- **THEN** only the two soonest are shown for that line and direction

#### Scenario: No trains
- **WHEN** the API returns no arrivals for the station
- **THEN** the arrivals area shows a "no upcoming trains" message instead of an empty list

### Requirement: CTA arrival time presentation
The app SHALL show minutes away computed from the API's own prediction time and arrival time (so it does not depend on the Pi's clock or time zone), SHALL show "Due" for arrivals flagged as approaching or under one minute away, and SHALL mark delayed arrivals and scheduled (not live) predictions distinctly from live ones.

#### Scenario: Minutes from API times
- **WHEN** an arrival's arrival time is 4 minutes after the API's prediction time
- **THEN** the row shows 4 min, even if the Pi's clock is wrong

#### Scenario: Approaching train
- **WHEN** an arrival is flagged as approaching
- **THEN** the row shows "Due"

#### Scenario: Delayed train
- **WHEN** an arrival is flagged as delayed
- **THEN** the row carries a delay marker visible without color

#### Scenario: Scheduled prediction
- **WHEN** an arrival is flagged as scheduled rather than live
- **THEN** the row is marked as scheduled so it is not mistaken for a live prediction

### Requirement: Soon-arriving CTA trains emphasized
The CTA screen SHALL show a proximity meter on each arrival that is 10 minutes away or less, filling as the train gets closer, and SHALL show arrivals further out as plain rows.

#### Scenario: Meter fills as train nears
- **WHEN** an arrival drops from 8 to 2 minutes away
- **THEN** its meter shows a fuller bar than before

#### Scenario: Far arrival
- **WHEN** an arrival is more than 10 minutes away
- **THEN** its row has no meter

### Requirement: CTA station header
The CTA screen SHALL show the configured station's name from the API response, and the names of the lines seen in its arrivals, in the header area of the screen.

#### Scenario: Station name shown
- **WHEN** arrivals have loaded
- **THEN** the screen shows the station name returned by the API

### Requirement: CTA service alerts pane
The app SHALL show active service alerts for the lines serving the configured station in a pane at the bottom of the screen, most severe first, truncated to fit one line each. When there are none, it SHALL show a "no alerts" line.

#### Scenario: Active alert
- **WHEN** the alerts API reports an active alert affecting a line at the station
- **THEN** the alerts pane shows its headline prefixed with the affected line

#### Scenario: Several alerts
- **WHEN** more alerts exist than fit in the pane
- **THEN** the most severe are shown and a "+N more" count is shown for the rest

#### Scenario: No alerts
- **WHEN** the alerts API reports no active alerts
- **THEN** the pane shows that there are no alerts

#### Scenario: Alerts failing does not hide arrivals
- **WHEN** the alerts API fails but the arrivals API works
- **THEN** arrivals keep updating and the alerts pane marks its data as unavailable or stale

### Requirement: CTA periodic refresh
The app SHALL refresh arrivals at a configurable interval defaulting to 30 seconds, and alerts at a configurable interval defaulting to 300 seconds, without user interaction. Intervals SHALL NOT be configurable below 15 seconds for arrivals, to respect the API's daily request limit.

#### Scenario: Arrivals update
- **WHEN** predictions change at the API
- **THEN** the displayed minutes reflect the change within one refresh interval

#### Scenario: Interval too short
- **WHEN** the config sets the arrivals interval below 15 seconds
- **THEN** the app refuses to start with an error naming the setting

### Requirement: Countdown between refreshes
The app SHALL advance each arrival's or departure's displayed minutes between refreshes based on elapsed time so a row never shows a time that is already in the past.

#### Scenario: Time passes between polls
- **WHEN** 60 seconds pass after a poll that showed an arrival 3 minutes away and the next poll has not completed
- **THEN** the row shows about 2 minutes (or "Due")

### Requirement: Configuration
The app SHALL read its settings from a TOML file with an optional `[cta]` section (API key, station id, refresh intervals) and an optional `[metra]` section (API token, stop id, refresh intervals), plus a screen-switch interval. A screen SHALL be enabled only when its section is present, and the app SHALL refuse to start when a present section lacks its key or id, or when neither section is present.

#### Scenario: Missing key in a present section
- **WHEN** the config has a `[cta]` section without an API key
- **THEN** the app exits with an error saying the CTA key is required

#### Scenario: Only one agency configured
- **WHEN** the config has a `[cta]` section and no `[metra]` section
- **THEN** the app starts and shows only the CTA screen, with no screen switching

#### Scenario: Nothing configured
- **WHEN** the config has neither section
- **THEN** the app exits with an error saying at least one of cta or metra must be configured

### Requirement: Secrets are protected
The app SHALL log a warning naming the configuration file when it is readable by users other than its owner, and SHALL NOT write the CTA key or the Metra token to logs or show either on screen.

#### Scenario: Config file permissions
- **WHEN** the configuration file holding the keys is readable by users other than its owner
- **THEN** the app logs a warning naming the file

#### Scenario: Keys not exposed
- **WHEN** the app logs a request or an error
- **THEN** the log text does not contain the CTA key or the Metra token

### Requirement: CTA API errors shown on screen
The app SHALL show a clear on-screen message when the API rejects the request (for example an invalid key or an unknown station, which the API reports in the response body with HTTP 200), instead of showing an empty or misleading arrivals list.

#### Scenario: Invalid key
- **WHEN** the API responds with an error code for an invalid key
- **THEN** the screen shows an API key error and keeps retrying at the refresh interval

#### Scenario: Unknown station
- **WHEN** the API responds with an error code for an invalid station id
- **THEN** the screen shows a station error naming the configured id

### Requirement: Stale data when an API is unreachable
For each screen, the app SHALL stay running when that agency's API is unreachable, keep showing the last known arrivals or departures marked as stale with their age, and resume normal display when the API returns. Predictions older than 5 minutes SHALL NOT be shown as live. A failure of one agency SHALL NOT affect the other agency's screen.

#### Scenario: API goes away
- **WHEN** an API stops responding after its data was loaded
- **THEN** that screen keeps the last data on screen with a stale marker and the time since the last successful update

#### Scenario: Unreachable at startup
- **WHEN** the app starts and the API has never responded
- **THEN** the screen shows a waiting message and keeps retrying

#### Scenario: Recovery
- **WHEN** the API responds again
- **THEN** the stale marker disappears and data updates normally

### Requirement: Metra departures for the configured stop
The Metra screen SHALL show upcoming departures for the single stop configured by its Metra stop id, in both directions, each row giving the route, the destination or headsign, the minutes until departure and the scheduled departure time, ordered by direction and then by soonest departure. It SHALL show at most the configured number of departures per direction, defaulting to 3, and SHALL show a "no upcoming trains" message when there are none.

#### Scenario: Departures listed
- **WHEN** the realtime feed and schedule yield departures at the stop
- **THEN** each appears as a row with route, destination, minutes away and scheduled time, soonest first within its direction

#### Scenario: Departure limit
- **WHEN** five inbound departures exist and the limit is 3
- **THEN** only the three soonest inbound departures are shown

#### Scenario: No trains
- **WHEN** no departures remain at the stop
- **THEN** the screen shows a "no upcoming trains" message

### Requirement: Metra prediction presentation
The Metra screen SHALL base minutes away on the realtime predicted time when the feed has one for the trip and on the scheduled time otherwise, SHALL mark delayed trains with a delay marker and the delay amount visible without color, SHALL mark schedule-only trains distinctly from realtime ones, SHALL show "Due" under one minute, and SHALL hide trips the feed reports as canceled while indicating how many were canceled.

#### Scenario: Realtime prediction
- **WHEN** the feed reports a predicted departure 4 minutes from now for a trip
- **THEN** its row shows 4 min

#### Scenario: Delayed train
- **WHEN** a trip's predicted time is later than its scheduled time
- **THEN** the row shows the delay (for example `+6`) and the delay marker

#### Scenario: Schedule only
- **WHEN** the feed has no update for a trip
- **THEN** the row uses the scheduled time and is marked as scheduled

#### Scenario: Canceled trip
- **WHEN** the feed reports a trip as canceled
- **THEN** it is not listed and the screen notes the number of canceled trains

### Requirement: Metra schedule data
The app SHALL obtain station names, headsigns, routes and scheduled stop times from Metra's static GTFS schedule, SHALL cache it on disk and refresh it at most once a day, and SHALL keep using the cached copy when a refresh fails. It SHALL load only what is needed for the configured stop.

#### Scenario: First start
- **WHEN** the app starts with no cached schedule
- **THEN** it downloads the schedule, caches it and then shows departures

#### Scenario: Refresh fails
- **WHEN** the daily schedule refresh fails
- **THEN** the app keeps using the cached schedule and retries later without interrupting the display

#### Scenario: No schedule and no network
- **WHEN** no cached schedule exists and the download fails
- **THEN** the Metra screen shows a waiting message naming the missing schedule and keeps retrying

### Requirement: Metra periodic refresh
The app SHALL refresh Metra realtime trip updates at a configurable interval defaulting to 30 seconds and Metra alerts at a configurable interval defaulting to 300 seconds, SHALL refuse intervals below 15 seconds for trip updates, and SHALL advance displayed minutes between refreshes by elapsed time.

#### Scenario: Departures update
- **WHEN** a trip's predicted time changes in the feed
- **THEN** the displayed minutes reflect the change within one refresh interval

#### Scenario: Interval too short
- **WHEN** the config sets the Metra trip update interval below 15 seconds
- **THEN** the app refuses to start with an error naming the setting

### Requirement: Metra service alerts pane
The Metra screen SHALL show active Metra alerts that affect the configured stop or its route in a pane at the bottom of the screen, one truncated line each, most recently starting first, with a "+N more" count for the rest and a "no alerts" line when there are none. A failing alerts feed SHALL NOT hide departures.

#### Scenario: Active alert
- **WHEN** an active alert affects the configured route
- **THEN** the alerts pane shows its header text prefixed with the route

#### Scenario: No alerts
- **WHEN** no active alert affects the stop or route
- **THEN** the pane shows that there are no alerts

#### Scenario: Alerts failing
- **WHEN** the alerts feed fails but trip updates work
- **THEN** departures keep updating and the pane marks its data as unavailable or stale

### Requirement: Metra API errors shown on screen
The Metra screen SHALL show a clear on-screen message when the realtime API rejects the token or the stop id is not in the schedule, instead of an empty or misleading list, and SHALL keep retrying at the refresh interval.

#### Scenario: Invalid token
- **WHEN** the API rejects the token as unauthorized
- **THEN** the screen shows a Metra token error

#### Scenario: Unknown stop
- **WHEN** the configured stop id is not found in the schedule
- **THEN** the screen shows a stop error naming the configured id

### Requirement: Alternating screens
When both agencies are configured, the app SHALL alternate between the CTA screen and the Metra screen, showing each for a configurable number of seconds (default 20) within its single rotation slot, and SHALL show in the header which screen is active and how many there are. A screen SHALL keep updating its data while it is not visible.

#### Scenario: Alternation
- **WHEN** both screens are configured and the switch interval is 20 seconds
- **THEN** the CTA and Metra screens alternate every 20 seconds

#### Scenario: Active screen marker
- **WHEN** either screen is shown
- **THEN** the header shows which of the screens is active

#### Scenario: Hidden screen stays fresh
- **WHEN** the Metra screen has been hidden for a minute and becomes visible
- **THEN** it shows data refreshed on its own schedule, not data from when it was last visible

#### Scenario: Screen in an error state
- **WHEN** one agency's screen is in a waiting or error state
- **THEN** it still takes its turn so the problem is visible

### Requirement: Fits the shared display
Each screen SHALL render with the shared header, indicator, theme, size guard and console-safe character set, so it fits in the 60x20 minimum terminal and shows the rotation indicator like every other app.

#### Scenario: Minimum size
- **WHEN** the terminal is 60 columns by 20 rows
- **THEN** on each screen the station, arrivals or departures and the alerts pane are all visible without wrapping or garbling

#### Scenario: Too small
- **WHEN** the terminal is smaller than 60x20
- **THEN** the app shows the shared "terminal too small" message

#### Scenario: Rotation indicator
- **WHEN** the rotator's state is fresh
- **THEN** the header shows the rotation indicator

### Requirement: Joins the rotation without urgent signals
The app SHALL be started and restarted by the existing session like any other app and SHALL appear in the rotation as one normal entry, however many screens it has. It SHALL NOT raise urgent signals.

#### Scenario: Normal rotation
- **WHEN** `transit-tui` is listed in the apps file and the rotator config
- **THEN** it is shown for its dwell time in its configured position in the cycle

#### Scenario: Never takes over
- **WHEN** trains are due or alerts are active
- **THEN** the app does not write a signal file and the rotation schedule is unchanged

### Requirement: Installable with the device
The deploy assets SHALL install the app binary, a mode-0600 example config and a writable cache directory for the app's user, list the app for the session, and remove the binary and cache on uninstall, with the install script prompting the user to add the CTA key, Metra token and station ids when they are not set.

#### Scenario: Install
- **WHEN** the install script runs
- **THEN** `transit-tui`, `/etc/pihome/transit-tui.toml` (mode 0600) and the cache directory are installed and the app is listed in the apps file

#### Scenario: Rerun keeps config
- **WHEN** the install script is rerun after the user edited `transit-tui.toml`
- **THEN** the user's config is left unchanged
