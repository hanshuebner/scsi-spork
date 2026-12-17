# Support bot

A web service where owners of a board describe a problem in a form (board,
system, firmware version, problem, logs, configuration) and then talk to an
assistant that investigates it. It runs at
<https://scsi-spork.classic-computing.de/> for everyone with an account in
the VzEkC forum, members of the club or not.

## How it works

| Part | Where |
|---|---|
| The assistant: Claude Opus 5.5 with the prompt in `agents/support.md` | Claude Managed Agents: Anthropic runs the agent and its sandbox |
| Its sandbox: the public GitHub repository and the user's files, no network access (`environments/support.yaml`) | Anthropic |
| Form, chat page, limits (`spork_support/`) | this service |
| The tool `check_config`: a configuration read by the firmware's parser (`crates/spork-cli/src/bin/spork-config-check.rs`) | this service |

| The login with the forum account | Apache with `mod_auth_openidc` in front of this service |

`/` and `/privacy` are public: they say what happens with a report and that
it takes a forum account. `/help` and `/api/` are behind the login, and a
conversation is open to the account that started it.

Each page is in one language, German or English: the one chosen with the
link in the page's header (kept in a cookie), or else the first of the
browser's languages the service has, or else German. The pages are in
`spork_support/pages/<language>/`, the scripts' texts in `static/texts.js`,
the server's messages in `texts.py`.

"Get help" on a board's web page opens `/` and hands it the board's logs,
configuration and settings inside the browser (WEB-180, WEB-181). They wait
in that browser tab until the user has logged in, and fill in the form.

Conversations live in the agent's sessions at Anthropic. The service keeps a
SQLite file with the forum account's number, the session's ID, the first line
of the problem and the time.

## Set up

The agent and its environment are created once, from the repository's root,
with Anthropic's command line tool
([installation](https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart)):

```sh
ant auth login
ant apply --dry-run -v support-bot/agents/support.md support-bot/environments/support.yaml
ant apply support-bot/agents/support.md support-bot/environments/support.yaml
```

This writes `claude-lock.json` with the two IDs; commit it. After a change of
the prompt, `ant apply` again: new conversations use the new version.

To try the service on your own machine, without Apache and the login:

```sh
cargo build --release -p spork-cli --bin spork-config-check
cd support-bot
python3 -m venv .venv && .venv/bin/pip install .
export SPORK_AGENT_ID=agent_... SPORK_ENVIRONMENT_ID=env_... SPORK_DEV_USER=me
export SPORK_CHECKER=../target/release/spork-config-check
.venv/bin/spork-support      # http://127.0.0.1:8733/
```

## Deployment

The playbook `spork-support.yml` in the club's repository
[vzekc/infra](https://github.com/vzekc/infra) installs the service,
its Apache virtual host with `mod_auth_openidc` and the certificate on the
club's web server (vm03). It builds `main` of the GitHub mirror of this
repository, or the commit `spork_support_ref` names, which has to hold
`claude-lock.json`. Before the first run:

1. Register an OAuth client `scsi-spork` in the forum's ACP, open to every
   account, with the redirect URI
   `https://scsi-spork.classic-computing.de/oidc/redirect` and the scope
   `openid`. Its secret goes to `~/.config/spork-support/oidc-client-secret`.
2. Create an API key in the club's Anthropic organization, in the workspace
   in which `ant apply` created the agent, with a monthly spend limit. It
   goes to `~/.config/spork-support/anthropic-api-key`.
3. Commit and push `claude-lock.json`.

Then, in that repository, `ansible-playbook spork-support.yml`.

## Settings

| Variable | Default | |
|---|---|---|
| `SPORK_AGENT_ID`, `SPORK_ENVIRONMENT_ID` | required | from `claude-lock.json` |
| `SPORK_USER_HEADER` | `oidc_claim_sub` | request header with the forum account |
| `SPORK_DEV_USER` | unset | account of requests without the header, for trying the service; never set it on a server |
| `SPORK_DATABASE` | `support.sqlite3` | |
| `SPORK_CHECKER` | `spork-config-check` | path of the configuration checker |
| `SPORK_REPOSITORY` | the project on GitHub | what the assistant searches |
| `SPORK_BUDGET_CENTS` | 300 | what one conversation may cost at list prices |
| `SPORK_DAILY_CHATS` | 30 | new conversations in 24 hours |
| `SPORK_DAILY_CHATS_PER_USER` | 4 | the same of one account |
| `SPORK_RETENTION_DAYS` | 90 | age at which conversations are deleted, here and at Anthropic |
| `SPORK_LISTEN`, `SPORK_PORT` | `127.0.0.1`, 8733 | |

## Privacy and safety

- The entry page says that Anthropic analyses the report. Next to the login
  it has a checkbox for that consent alone, and one for checking the report
  for personal details; the browser keeps both until they are unticked
  there, and the form asks for what is missing. With both ticked, the entry
  page goes on to the form by itself (after taking a board's report);
  `/?consent` shows it to change them. The service sends nothing
  without it. Users withdraw it by deleting the conversation.
- The notices about Anthropic, AI and data protection carry an "I
  understand" checkbox that hides them in that browser until "Show notices"
  brings them back; the consent checkbox stays.
- The forum account is not sent to Anthropic.
- The service trusts the account header, so it listens on the loopback
  address, and Apache removes the header from what clients send.
- Values of `password`, `passphrase` and `psk` settings are removed before
  anything leaves the service. Network names and other details stay.
- The assistant reads text from strangers. Its sandbox has no network access
  and no credentials, and its one tool here only parses text. The page shows
  answers as text, with links to http and https addresses only.

## Tests

```sh
.venv/bin/pip install -e '.[test]' && .venv/bin/pytest
```

They run the service against a stand-in for the Claude API and build the
configuration checker. They say nothing about the quality of the answers: for
that, send reports with a known cause and read what comes back.
