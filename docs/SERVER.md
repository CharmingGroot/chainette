# HTTP service

`chainette-server` applies rules to events over HTTP, for applications in any language. The
results are identical to the results of the [command](CLI.md).

The service stores no events and no results. Each request contains all events of the
evaluation, including the events for an explanation.

```sh
cargo install chainette-server
chainette-server --rules web=rules/web --topology web=web.yaml --rules jobs=jobs.yaml
curl --data-binary @events.jsonl http://127.0.0.1:8096/v1/run/web
```

| Path | Response |
|---|---|
| `POST /v1/run/<name>` | the report for the events in the request body |
| `POST /v1/explain/<name>` | the explanations for the events in the request body |
| `POST /v1/check` | the errors of the rule file in the request body |
| `POST /v1/diff` | the [differences](#differences-between-two-reports) between the two reports in the request body |
| `GET /healthz` | 200 while the process is running |
| `GET /readyz` | 200 after all rules have been read |

`<name>` is a name that was given with `--rules`.

## Requests

The body contains the events in the format of the [event files](CLI.md#events). The body of the
response is the output of [`run --json`](CLI.md#run) or
[`explain --json`](CLI.md#values-of-the-conditions).

The parameters correspond to the options of the command:

| Parameter | Paths | Description |
|---|---|---|
| `as_of` | `run`, `explain` | time up to which the events are complete. The default is the time of the latest event |
| `max_comparisons` | `run`, `explain` | skips each rule that requires more comparisons, up to the limit of the service |
| `skip_invalid` | `run`, `explain` | `true` excludes invalid lines and events |
| `result` | `explain` | id of a created or provisional result |
| `rule` | `explain` | explains only this rule |
| `event` | `explain` | id of an event. The parameter can be repeated |
| `silent` | `explain` | evaluates whether this entity is a cause without an event |

Values have to be encoded for a URL. `%23` is `#`, and `%2B` is `+`, which occurs in the ids of
results and in the offset of a time:

```sh
curl --data-binary @events.jsonl \
  'http://127.0.0.1:8096/v1/explain/jobs?result=repeated-failure%234'
```

## Differences between two reports

The body of `POST /v1/diff` contains two responses of `POST /v1/run/<name>`:

```json
{ "previous": { "as_of": "..." }, "current": { "as_of": "..." } }
```

The response is the output of [`diff --json`](CLI.md#diff). The service does not store the
previous report. The application stores it and sends it with the next request.

## Headers of the response

| Header | Description |
|---|---|
| `chainette-rules-digest` | SHA-256 of the contents of the rule files in the order of their paths, followed by the topology files and the settings file |
| `chainette-skipped-rules` | number of [skipped rules](RULES.md#skipped-rules). The result is incomplete if the number is not 0 |
| `chainette-excluded-lines` | number of lines that `skip_invalid` excluded |

For a single rule file without other files, the digest is equal to the output of `sha256sum`.

## Errors

The body of an error is a JSON object. `line` and `rule` are included if they are known:

```json
{
  "errors": [
    {
      "line": 2,
      "message": "column 11: missing field `at`"
    }
  ]
}
```

| Status | Meaning |
|---|---|
| 400 | invalid events, rules, reports or parameters |
| 404 | the path, the name, the rule, the event or the result does not exist |
| 405 | the path requires another method |
| 413 | the body is larger than `--max-body-bytes` |
| 503 | `--max-requests` or `--timeout` is exceeded |

A response contains at most 100 errors and the number of further errors.

`POST /v1/check` returns an empty list with status 200 if the rule file is valid. It evaluates
the file without other files and without a topology. The [settings](RULES.md#settings) have their
default values.

## Changed files

With `--reload <seconds>`, the service reads the files again at this interval. A changed rule set
replaces the previous one if it is valid. Otherwise, the previous rule set remains in use, and
the errors are written to the standard error. An active request is completed with the rule set
with which it was started.

A file should be replaced by renaming a complete file, because a partially written file can be
valid. If several files are changed, they can be replaced together by a symbolic link to a
directory.

The service does not start if a rule set is invalid.

## Options

| Option | Default | Description |
|---|---|---|
| `--rules <name>=<path>` | | rule file, or directory with rule files. The option can be repeated with other names |
| `--topology <name>=<path>` | | topology file, or directory with topology files, for the rules with this name |
| `--settings <name>=<file>` | | file with values that replace the default values of the [settings](RULES.md#settings) in the rules with this name |
| `--reload <seconds>` | | interval at which the files are read again |
| `--listen <address>` | `127.0.0.1:8096` | address and port |
| `--max-body-bytes <number>` | 67108864 | largest request body |
| `--max-requests <number>` | number of processors | largest number of simultaneous evaluations, up to 1024 |
| `--max-comparisons <number>` | 1000000 | skips each rule that requires more comparisons |
| `--threads <number>` | 1 | number of threads that evaluate the rules for each request. It has no effect on the result |
| `--timeout <seconds>` | 30 | time limit of a request, from the header to the end of the evaluation |

The same rules can be used with several names and different settings:

```sh
chainette-server --rules south=rules --rules north=rules --settings north=north.yaml
```

A request cannot change the settings. The report contains the applied values.

With `--threads`, up to `--max-requests` times `--threads` threads evaluate rules at the same
time. A larger number reduces the time of a single request with many rules if processors are
available.

An evaluation cannot be interrupted. After the time limit, it continues until it is complete, and
it is counted in `--max-requests` until then.

After SIGTERM, the service accepts no further connections and completes the active requests.

## Access

The service provides neither authentication nor TLS. By default, only processes on the same host
can connect. If another address is set with `--listen`, access has to be restricted by other
means, such as a proxy or a network policy.
