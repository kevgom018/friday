# 0013. Moodle through its mobile web-service token

- **Status**: Accepted (implemented in Phase 4). How the token is obtained is replaced by
  [0025](0025-moodle-sign-in.md).
- **Date**: 2026-12-22
- **Requirements**: FR-25, NFR-5

## Context

The owner's school runs Moodle at `https://online.upr.edu`. Its public configuration
(checked 2026-12-22) shows web services and the mobile-app service enabled, and that
students sign in through UPR's Microsoft 365 (single sign-on with MFA), so Moodle's
username-and-password token endpoint won't work for them. Scraping web pages is
fragile and breaks with theme changes.

## Decision

Use Moodle's official web-service API with the token the Moodle mobile app uses
(service `moodle_mobile_app`). The user obtains it from their Moodle profile
(Preferences > Security keys) or through the mobile app's browser sign-in flow, and
stores it with `friday auth set moodle`. A Friday MCP server
([0009](0009-integrations-as-mcp-servers.md)) uses it to read courses, assignments, due
dates and grades.

## Consequences

- A stable, documented API instead of scraping, and no password handled by Friday.
- The token acts as the user on Moodle: it must stay in the keychain, and the
  integration should use read-only functions.
- Tokens can expire or be revoked; the integration must say clearly when to get a new
  one.
- Depends on UPR keeping the mobile service enabled.

## Alternatives considered

- **Username and password login**: impossible with Microsoft 365 single sign-on.
- **Scraping the web interface**: fragile, and needs the SSO session.
- **Calendar export (ICS) only**: no grades or assignment details; kept as a fallback for
  due dates.
