# public-assets-service

Serves a git repository over HTTP.

The service keeps a local checkout of one branch of one repository, pulls it on a timer (once a
minute by default), and answers `GET` requests straight out of it: `GET /flags/ABW.svg` is
`flags/ABW.svg` of the commit which is currently checked out. Push into the repository, and within
a minute - or immediately, if a webhook is wired up - the new content is what is being served.

The repository is named in the settings, so the service is not tied to any particular one.

## How it works

- **The content lives in memory.** A pull that moved the branch reads the whole checkout into a
  new snapshot - content, `ETag` and content type per file - and swaps it in as a whole. A request
  is a hash map lookup: nothing is read from the disk while it is being handled, and `git`
  rewriting the folder is invisible to whoever is reading at that moment.
- **A pull is `fetch` + `reset --hard` + `clean`,** not `git pull`. The checkout is a read-only
  mirror of the branch, so there is nothing to merge and no state a human would have to untangle -
  every pass ends exactly at the tip of the branch, whatever the folder was left in. A file
  deleted from the repository stops being served.
- **A pull which changed nothing costs nothing.** The commit is compared with the one the content
  in memory was built from; the files are re-read only when they differ.
- **A pull which fails is not fatal.** The previously published content keeps being served and the
  next tick tries again. Same at startup: an unreachable remote gives a service which answers
  `503` and keeps trying, not a crash loop.

## Serving

The repository is mapped onto the service one to one - by default from the root, so `flags/ABW.svg`
of the repository is `GET /flags/ABW.svg`. Paths are matched case-insensitively, and a path which
ends with `/` is answered with the `index.html` of that folder.

`path` in the settings mounts the repository under a prefix instead, which is what makes the whole
service routable by one path in a reverse proxy:

```yaml
path: public-assets
```

```
GET /public-assets/flags/ABW.svg   ->   flags/ABW.svg of the repository
GET /flags/ABW.svg                 ->   404, that url is not this service's
```

The prefix is matched case-insensitively and on whole segments, so `/public-assets-old/...` is not
swallowed by a `/public-assets` mount. `/public-assets` and `/public-assets/` both mean the root of
the served tree. Nested prefixes (`cdn/public-assets`) work the same way.

`/api/...` and `/swagger` stay at the root whether a prefix is configured or not - they are the
service, not the content. If the proxy only routes the prefix onwards, the force-pull endpoint
needs a rule of its own.

Every response carries an `ETag` (sha256 of the content) and the `Cache-Control` from the
settings. The default `no-cache` means "keep the copy, but check with me" - the client sends
`If-None-Match` and gets a bodyless `304` back until the file actually changes. Because the ETag
is a checksum of the file and not of the commit, a push which touches one file does not invalidate
the others.

| Request | Answer |
|---|---|
| `GET /<path in the repo>` | `200` with the file, `ETag`, `Cache-Control` |
| the same with a matching `If-None-Match` | `304`, no body |
| `GET` of a path which is not in the repository | `404` |
| `GET` outside the configured `path` prefix | `404` |
| `GET` before the first successful sync | `503` + `Retry-After` |
| `POST /api/pull/force` | pulls right now, see below |
| `GET /swagger/index.html` | the api description |

## Forcing a pull

`POST /api/pull/force` pulls without waiting for the timer and answers with what the repository is
at:

```json
{"updated":true,"commit":"2cd07d7...","filesAmount":217,"totalSize":542885}
```

`updated: false` means the remote was already at the commit being served, so nothing was re-read.

`webhook_secret` in the settings closes the endpoint, and there are two ways through it:

- **A GitHub webhook.** Add one to the served repository - payload `application/json`, event
  `push`, `Secret` equal to `webhook_secret` - pointing at `https://<host>/api/pull/force`. GitHub
  signs the body, and the signature is what authenticates the call.
- **A human.** `curl -X POST -H "X-Api-Key: <webhook_secret>" https://<host>/api/pull/force`.

Without `webhook_secret` the endpoint is open to anyone who can reach the service, which is only
acceptable when it is not published.

## Settings

`~/.public-assets-service` (`/root/.public-assets-service` in the container), snake_case keys. See
[settings-template.yaml](settings-template.yaml) for the annotated version.

Two of them are required:

```yaml
repo_url: https://github.com/MyJetTools/public-assets.git
local_folder: ~/public-assets-repo
```

`local_folder` belongs to the service alone - every sync wipes whatever is in it and is not in the
repository.

Everything else has a default, shown here as it would be written down:

```yaml
branch: main
path: /                 # the root; see Serving above
pull_interval_sec: 60
http_port: 8000
git_timeout_sec: 60
cache_control: no-cache
```

A private repository needs credentials, matching the scheme of `repo_url`:

- `git@github.com:owner/repo.git` → `ssh_private_key_file`, the private half of a deploy key of
  the repository. Mount it into the container and point the setting at it.
- `https://github.com/owner/repo.git` → `github_token`, a token with read access. It is handed to
  `git` as a header on every call, so it is never written into `.git/config` and never becomes
  part of a url on the disk.

## Deployment

```yaml
services:
  public-assets-service:
    image: ghcr.io/myjettools/public-assets-service:0.1.0
    ports:
      - "8000:8000"
    volumes:
      - ~/settings/public-assets-service.yaml:/root/.public-assets-service:ro
      # Optional. Without it the checkout is inside the container and is re-cloned on every
      # restart, which for a small repository costs a second.
      - ~/data/public-assets-service:/root/public-assets-repo
```

The image is built by `.github/workflows/release.yaml` on a tag push - `git tag 0.1.0 && git push
origin 0.1.0` - and lands in `ghcr.io/<owner>/<repo>:<tag>`. The workflow is generated by
`build.rs` via `ci-utils`; the `Dockerfile` is hand-written and committed, because the image needs
a `git` binary and the generated one has no place to put the `apt install` layer.

## Worth knowing

- **`/api/...` and `/swagger` shadow the repository.** They are matched before the files are, so a
  repository containing `api/pull/force` would not be able to serve it.
- **Only `GET` is served.** A `HEAD` of an existing asset answers `404`.
- **The whole repository is held in memory,** in an amount roughly equal to the size of the
  checkout, and twice that for the moment a new snapshot is being built. That is the right trade
  for the assets this is made for and the wrong one for a repository of gigabytes.
- **Responses are not compressed.** For a repository of svg / json / css that is real traffic left
  on the table; put a compressing proxy in front, or add pre-compression to the snapshot.
