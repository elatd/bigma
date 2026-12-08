# Figma REST API: research memo for a local "archive my whole Figma account" desktop app

Research date: 2026-09-24. Sources are official only:
- developers.figma.com REST API docs, all fetched 2026-09-24. The changelog's newest entry is 2026-09-17.
- The official OpenAPI spec, `figma/rest-api-spec`, at `openapi/openapi.yaml`. Version **0.42.0**, commit `04fbbc71`, dated 2026-08-11. The spec is itself labelled "beta".
- help.figma.com articles.
- For the branch URL format only: Figma's own GitHub repo `figma/mcp-server-guide`.

On wording: to respect copyright limits, doc statements below are **paraphrased** unless shown in quotation marks. Identifiers, enum values, numbers, header names and endpoint paths are exact.

"**Not documented**" means I searched the pages listed for that item and found nothing. For those items, design for the worst case and verify empirically.

---

## 0. Key findings that should shape the design

1. **You cannot discover team, organization or Drafts IDs through the API.**
   - The folders docs state that team IDs cannot be obtained programmatically (exact wording quoted in B.1).
   - The user has to paste team URLs; you parse the ID from them.
   - Team folder listings omit Drafts. A 2026-09-26 live test found that the Drafts breadcrumb inside a file exposes a folder ID, and `GET /v2/folders/:id/files` listed every file in that Drafts space. This behavior is not documented; individual file URLs remain a fallback.
2. **Enumeration moved to the v2 "folders" endpoints on 2026-08-10.**
   - Projects were renamed "folders". Paid plans can nest folders up to 10 levels deep.
   - The v1 `projects` endpoints are deprecated. On plans with nested folders, `GET /v1/teams/:id/projects` returns only the top-level folders.
   - The v2 endpoints need the **new `folders:read` scope**. It is not in the legacy `files:read` bundle.
3. **Rate limits have been enforced for personal access tokens since 2025-11-17.** They depend on three things: the tier of the endpoint, the user's seat, and **the plan where the file lives**.
   - All "get content" calls are Tier 1: `GET /v1/files`, `/nodes` and `/v1/images`.
   - **If the file lives in a Starter plan (the free tier), Tier 1 is capped per month for every seat type, including Full seats.**
     - The docs table says Up to 20/month.
     - The prose on the same page, and on the help-center page, says up to 6 per month. The two conflict.
   - On paid plans, Full and Dev seats get 10/min (Professional), 15/min (Organization) or 20/min (Enterprise) for Tier 1.
   - View and Collab seats on paid plans are also capped monthly for Tier 1: Up to 20/month in the dev docs, Up to 6/month in the help center.
   - **Consequences:**
     - Archive before a downgrade.
     - The archiving user needs a Full or Dev seat.
     - Keep Tier-1 calls per file to a minimum.
     - Use the Tier-3 `GET /v1/files/:key/meta` endpoint for change detection.
4. **Personal access tokens:**
   - Send them in the `X-Figma-Token` header.
   - Maximum lifetime is **90 days**. Non-expiring tokens can no longer be created (since 2025-04-28).
   - The app needs a "token expired, paste a new one" flow.
5. **Product coverage is uneven.**
   - `GET /v1/files` documents only `editorType` `figma` (Design, which includes Draw) and `figjam`.
   - `GET /v1/files/:key/meta` also lists `slides`, `buzz`, `sites` and `make`.
   - What `GET /v1/files` returns for Slides, Buzz, Sites or Make files is **not documented**.
   - There are no SLIDE node types in the REST spec.
6. **No API can download native files** (`.fig`, `.jam`, `.deck`, `.buzz`, `.site`, `.make`).
   - The only official route is the manual, one-file-at-a-time **Main menu → File → Save local copy**.
   - Local copies exclude version history and comments.
7. **Rendered image URLs expire.** Renders last 30 days; image-fill URLs last 14 days or less.
   - Download immediately.
   - Renders are capped at 32 megapixels and scaled down above that.
8. **Version history:**
   - The `versions` endpoint pages at most 50 per page.
   - Historical content is available through `?version=` on `GET /v1/files`, `/nodes` and `/v1/images`, but not on image fills or comments.
   - Starter teams (and drafts, per the help center) show only 30 days of history in the UI. Whether the API applies the same window is **not documented**.
9. **Errors:**
   - Most endpoints report an invalid or expired token as **403**, not 401. 401 only appears on the variables and dev-resources endpoints (and library analytics).
   - There are two different JSON error body shapes.

---

## 1. Summary table: endpoint → scope → rate-limit tier

How to read the columns:
- "PAT scope" is the scope the docs require. The same scope applies to OAuth.
- "Spec OAuth scopes" lists every scope the spec gives in the OAuth2 security entry. The spec also lists deprecated `files:read` as accepted on older endpoints.
- "PAT allowed (spec)" means `PersonalAccessToken` appears in that operation's `security`.
- Tier comes from the endpoint doc page and the rate-limit table.

| Endpoint | Use in archiver | PAT scope (docs) | Spec OAuth scopes | PAT allowed (spec) | Tier |
|---|---|---|---|---|---|
| `GET /v1/me` | show which account | `current_user:read` | `current_user:read`, `files:read` | yes | 3 |
| `GET /v2/teams/:team_id/folders` | top-level folders of a team | `folders:read` | `folders:read` | yes | 2 |
| `GET /v2/folders/:folder_id/folders` | direct subfolders | `folders:read` | `folders:read` | yes | 2 |
| `GET /v2/folders/:folder_id/files` | files directly in a folder | `folders:read` | `folders:read` | yes | 2 |
| `GET /v2/folders/:folder_id/meta` | folder metadata | `folder_metadata:read` | `folder_metadata:read` | **no.** Spec lists only PlanAccessToken and OAuth2; the docs don't say. | 3 |
| `GET /v1/teams/:team_id/projects` (deprecated) | legacy top-level projects | `projects:read` | `projects:read`, `files:read` | yes | 2 |
| `GET /v1/projects/:project_id/files` (deprecated) | legacy files in a project | `projects:read` | `projects:read`, `files:read` | yes | 2 |
| `GET /v1/projects/:project_id/meta` (deprecated) | legacy project metadata | `project_metadata:read` or `projects:read` | `project_metadata:read` | yes (docs say PATs and plan tokens are OK; public OAuth apps are not) | 3 |
| `GET /v1/files/:key` | full document JSON | `file_content:read` | `file_content:read`, `files:read` | yes | **1** |
| `GET /v1/files/:key/nodes` | JSON for chosen subtrees | `file_content:read` | same | yes | **1** |
| `GET /v1/images/:key` | render nodes to png/jpg/svg/pdf | `file_content:read` | same | yes | **1** |
| `GET /v1/files/:key/images` | download URLs for image fills | `file_content:read` | same | yes | 2 |
| `GET /v1/files/:key/meta` | light metadata, editorType, version | `file_metadata:read` | `file_metadata:read`, `files:read` | yes | 3 |
| `GET /v1/files/:key/versions` | version list | `file_versions:read` | `file_versions:read`, `files:read` | yes | 2 |
| `GET /v1/files/:key/comments` | comments | `file_comments:read` | `file_comments:read`, `files:read` | yes | 2 |
| `GET /v1/files/:key/comments/:comment_id/reactions` | reactions (paginated) | `file_comments:read` | same | yes | 2 |
| `GET /v1/files/:key/components` | published components in file | `library_content:read` | `library_content:read`, `files:read` | yes | 3 |
| `GET /v1/files/:key/component_sets` | published component sets in file | `library_content:read` | same | yes | 3 |
| `GET /v1/files/:key/styles` | published styles in file | `library_content:read` | same | yes | 3 |
| `GET /v1/teams/:team_id/components` | team library components | `team_library_content:read` | `team_library_content:read`, `files:read` | yes | 3 |
| `GET /v1/teams/:team_id/component_sets` | team library component sets | `team_library_content:read` | same | yes | 3 |
| `GET /v1/teams/:team_id/styles` | team library styles | `team_library_content:read` | same | yes | 3 |
| `GET /v1/components/:key`, `/v1/component_sets/:key`, `/v1/styles/:key` | single item by key | `library_assets:read` | `library_assets:read`, `files:read` | yes | 3 |
| `GET /v1/files/:key/variables/local` | variables (Enterprise only) | `file_variables:read` | `file_variables:read` | yes (plan token not listed) | 2 |
| `GET /v1/files/:key/variables/published` | published variables (Enterprise only) | `file_variables:read` | `file_variables:read` | yes | 2 |
| `GET /v1/files/:key/dev_resources` | Dev Mode links | `file_dev_resources:read` | `file_dev_resources:read` | yes | 2 |
| `GET /v1/oembed?url=` | oEmbed (optional) | `file_metadata:read` | `file_metadata:read` | yes (not supported for plan tokens) | 3 |

**Minimum PAT scopes for the archiver:**
- `current_user:read`
- `folders:read`
- `file_metadata:read`
- `file_content:read`
- `file_versions:read`
- `file_comments:read`

**Optional scopes:**
- `projects:read`, only for a v1 fallback.
- `library_content:read`, `team_library_content:read`, `library_assets:read`.
- `file_dev_resources:read`.
- `file_variables:read`, Enterprise only.

Source for scopes and tiers: each endpoint page under https://developers.figma.com/docs/rest-api/ and https://developers.figma.com/docs/rest-api/rate-limits/. Security entries are from the spec's `paths`.

---

## A. Authentication

### A.1 Personal access tokens (PATs)

**Header**
- `X-Figma-Token: <token>`. The PAT page says to pass the token in this header.
- The spec defines both `PersonalAccessToken` and `PlanAccessToken` as `apiKey` in header `X-Figma-Token`.
- OAuth tokens use `Authorization: Bearer <token>` instead.
- Source: https://developers.figma.com/docs/rest-api/personal-access-tokens/ and the spec's `components.securitySchemes`.

**Base URL**
- `https://api.figma.com`. Figma for Government uses `https://api.figma-gov.com`.
- HTTPS only. Since 2024-12-09, plain HTTP requests get **403** instead of a redirect.
- Sources: https://developers.figma.com/docs/rest-api/ and the changelog entry for 2024-11-25.

**Where to create a token (UI path)**

The developer docs give this path:
1. Log in, then open the file browser.
2. Click the account menu (top-left) and choose **Settings**.
3. Open the **Security** tab.
4. In **Personal access tokens**, click **Generate new token**.
5. Set the expiration and scopes, then click **Generate token**.

The token is shown only once. On the Security tab you can hover a token's name to see its scopes and roughly when it was last used (accurate to within a few minutes, per the docs). Revocation takes effect instantly.

- Sources: https://developers.figma.com/docs/rest-api/personal-access-tokens/ and https://help.figma.com/hc/en-us/articles/8085703771159-Manage-personal-access-tokens
- The help article gives the same path: account menu → Settings → Security → Personal access tokens → Generate new token → name, scopes, Return/Enter.
- The help article also says to generate a separate PAT for each integration.

**Direct URL to the settings screen**
- **Not documented.** No official page gives a deep link. I checked the PAT page, the help PAT article and the "View and manage account settings" help article.
- Empirically, `https://www.figma.com/settings` is a live route: it redirects 302 to `/login` when signed out.
- Whether it lands on the Security tab is unverified. Treat it as a convenience link and always show the menu path as well.

**Expiration**
- Changelog 2025-04-28: new PATs can have a **maximum expiry of 90 days**, and **non-expiring PATs can no longer be created**.
- The plan-access-token page also lists a 90-day maximum lifetime for PATs.
- Whether older non-expiring PATs still work: **not documented**.
- Which exact expiry presets the modal offers: **not documented**.
- Sources: https://developers.figma.com/docs/rest-api/changelog/ and https://developers.figma.com/docs/rest-api/plan-access-tokens/

**Scope names**

The official list is the Scopes page. The help article points there for the full list of PAT scopes. The docs do not separately describe how the modal groups or labels them.
- File scopes: `current_user:read`, `file_comments:read`, `file_comments:write`, `file_content:read`, `file_dev_resources:read`, `file_dev_resources:write`, `file_metadata:read`, `file_versions:read`.
- Enterprise-only file scopes: `file_variables:read`, `file_variables:write`.
- Deprecated file scope: `files:read`.
- Folder and project scopes: `folders:read`, `folder_metadata:read`, plus the deprecated `project_metadata:read` and `projects:read`.
- Library scopes: `library_analytics:read` (Enterprise), `library_assets:read`, `library_content:read`, `team_library_content:read`.
- Org-admin scopes, not relevant here: `org:activity_log_read`, `org:ai_metering_usage_read`, `org:developer_log_read`, `org:discovery_read`.
- Others: `selections:read`, `webhooks:read`, `webhooks:write`.
- The Scopes page also notes that scopes never grant more than the user's own permissions: you can only reach files you created or that were shared with you.
- Source: https://developers.figma.com/docs/rest-api/scopes/

**Is `files:read` deprecated or removed?**
- **Deprecated but still works** for tokens. The Scopes page marks it deprecated and says it keeps working, but recommends the granular scopes.
- **Removed for OAuth apps**, as part of the 2025 re-publishing requirement. The re-publish page says `files:read` and `file_read` are being removed.
- `folders:read` is **not** part of the `files:read` bundle. The migration list maps `files:read` to: `file_comments:read`, `file_content:read`, `file_metadata:read`, `file_versions:read`, `library_assets:read`, `library_content:read`, `current_user:read`, `projects:read`, `selections:read`, `team_library_content:read`, `webhooks:read`.
- For the v2 folder endpoints, the spec lists only `folders:read`. **A legacy `files:read` token should not be assumed to work with v2 folder enumeration.**
- Whether `files:read` or `projects:read` can still be ticked when creating a new PAT: **not documented**.
- Sources: https://developers.figma.com/docs/rest-api/scopes/ and https://developers.figma.com/docs/rest-api/republish-oauth-apps/

**Plan access tokens** (an alternative, not for personal use)
- Available on Organization and Enterprise plans only, and created only by org admins at `https://www.figma.com/developers/tokens`. Creating one requires 2FA or SSO.
- Maximum lifetime is 1 year. They can be limited to an allowlist of resources.
- They are not supported on `/v1/me`, `/v1/oembed`, or endpoints that need `file_comments:write`, `file_variables:write` or `file_code_connect:write`.
- Rate limits are tracked per token, per plan.
- Source: https://developers.figma.com/docs/rest-api/plan-access-tokens/

### A.2 Scope per endpoint

See the table in section 1.

### A.3 OAuth 2 infrastructure (why a PAT is the right choice)

Source: https://developers.figma.com/docs/rest-api/oauth-apps/, https://developers.figma.com/docs/rest-api/republish-oauth-apps/, https://developers.figma.com/docs/updates-to-figmas-developer-platform/

**App registration**
- Create the app at `figma.com/developers/apps`. It must be tied to a team or organization.
- You receive a Client ID and a **Client Secret**, shown once. The secret is needed both to exchange the code and to refresh tokens.

**Redirect URI**
- One or more redirect URLs must be registered.
- The docs list a callback URL on an external server as a prerequisite.
- Whether loopback or `localhost` redirects are allowed: **not documented**.

**Publishing states**
- Apps start in draft. A draft app can only be tested by you and your plan's admins.
- **Private** apps: publishing needs no Figma review, but only users in the owning team or org can use them.
- **Public** apps: Figma reviews them (reviewers need testing instructions).
- Every app must declare its scopes and explain why it needs each one.
- Apps not re-published by 2025-11-17 dropped back to draft and cannot call the API.

**Limits on public OAuth apps**
- Endpoints that need `folders:read`, and the `projects` endpoints, **cannot be used by public OAuth apps**.
- So a public OAuth app cannot enumerate folders at all. Sources: the folders and projects endpoint pages.

**Flow**
- Authorization-code flow only (`response_type=code`). The auth URL is `https://www.figma.com/oauth`.
- Token endpoint: `POST https://api.figma.com/v1/oauth/token`. The client credentials go in an HTTP Basic header.
- The authorization code expires **30 seconds** after it is issued.
- The login page must open in a real browser; embedded WebViews are not supported.
- Access tokens expire after 90 days by default. Refresh tokens are provided.

**PKCE**
- **Supported.** `code_challenge` is optional but highly recommended, and only S256 is accepted. `code_verifier` goes in the token exchange.
- The docs still describe the token exchange as using `client_id:client_secret` over HTTP Basic. Using PKCE without a client secret (a public client) is **not documented**.

**Conclusion.** OAuth would need: a registered app, a client secret shipped with the desktop app, a registered redirect, and either review (public) or a single-team restriction (private). A public app also loses `folders:read`. A PAT needs no infrastructure and supports every endpoint in section 1, so **use a PAT** and handle 90-day rotation.

---

## B. Enumeration

### B.1 Listing teams, orgs or workspaces

**There is no endpoint for this.** I checked all of the spec's `paths` (45+ operations). `GET /v1/me` returns only `id`, `handle`, `img_url` and `email`.

The folders docs say: "It is not possible to programmatically obtain team IDs." They tell you to open the team page in the file browser and take the ID that follows `team` in the URL. Their example: `https://www.figma.com/files/181033233908053158/team/1535685101263221741` has team ID `1535685101263221741`. The deprecated v1 projects endpoint description also says a team ID cannot be derived from a token.

Sources: https://developers.figma.com/docs/rest-api/folders-endpoints/, https://developers.figma.com/docs/rest-api/projects-endpoints/, https://developers.figma.com/docs/rest-api/users-endpoints/

Admin-only tools also don't provide team IDs:
- Org admins can download a CSV list of teams (Admin → Content → Teams → Get CSV). The CSV fields listed are name, owner, last active, folder count, members, access and workspace. **Team IDs are not listed.** Source: https://help.figma.com/hc/en-us/articles/18527655973015
- The Activity Logs API is Enterprise, org-admin only.

### B.2 `GET /v1/teams/:team_id/projects` (deprecated since 2026-08-10)

**Response (from the spec; the docs page shows no return value)**
- `name`: the **team's name**.
- `projects`: an array of `{ id, name }`.
- The spec types `id` as a string. The docs' Project type page says Number. **Treat it as a string.**

**Scope and tier**
- Scope: `projects:read`. The spec also accepts `files:read`.
- Tier 2.

**Behavior**
- Returns only projects visible to the token's user.
- On plans with nested folders, it returns **only top-level folders**.
- Public OAuth apps cannot use it.

Replacement: `GET /v2/teams/:team_id/folders`.
- Scope `folders:read`, Tier 2.
- Response: `name` (the team's name) and `folders[]` of `{ id, name, parent_folder_id }`. `parent_folder_id` is `null` for top-level folders.
- Visibility follows direct roles, inherited access, sharing audience and user groups.
- Errors: 400, 403 (token invalid or expired, or no access to the team), 404 (team not found).
- Sources: https://developers.figma.com/docs/rest-api/folders-endpoints/, https://developers.figma.com/docs/rest-api/projects-endpoints/, spec `GetTeamProjectsResponse` / `GetTeamFoldersResponse`, changelog 2026-08-10.

### B.3 `GET /v1/projects/:project_id/files` (deprecated)

**Parameter**
- `branch_data` (boolean, default false). Returns branch metadata for main files that have branches.

**Response (from the spec)**
- `name`: the **project's name**.
- `files[]` of `{ key, name, thumbnail_url, last_modified }`. Required fields: `key`, `name`, `last_modified`.
- The spec's v1 schema does **not** define `branches`, even though the parameter exists.

**Scope and tier**
- Scope: `projects:read`. The spec also accepts `files:read`.
- Tier 2.

Whether it includes files in nested subfolders: **not documented**.

Replacement: `GET /v2/folders/:folder_id/files`.
- Scope `folders:read`, Tier 2. Parameter `branch_data` (default false).
- Returns only the files **directly** inside the folder.
- Response: `name` (the folder's name) and `files[]` of `{ key, name, thumbnail_url, last_modified, branches? }`.
  - `branches[]` of `{ key, name, thumbnail_url, last_modified }` appears only when `branch_data=true` and the file has branches.
- Recurse into subfolders with `GET /v2/folders/:folder_id/folders`. It returns `name` (the parent's name) and `folders[]`.
- Folder listings do **not** include `editorType`. Use `GET /v1/files/:key/meta` (Tier 3) for that.

Folder metadata: `GET /v2/folders/:folder_id/meta` returns `{ id, name, thumbnail_url|null, file_count, updated_at, created_at }`. It needs `folder_metadata:read` and is Tier 3. The spec does not list PAT support for it (see section 1). You don't need it, because the files listing already gives the folder name.

Availability: the changelog says the v2 endpoints were added for plans that have nested folders enabled, and the folders rollout began 2026-08-03 and takes several weeks to reach everyone. Whether v2 works on plans not yet migrated, or on Starter (one folder), is **not documented**.
- Recommended approach: try v2 first, and on 400/404 fall back to v1. Record in the archive which method was used, because v1 may miss nested content.

Sources: https://developers.figma.com/docs/rest-api/folders-endpoints/, spec `GetFolderFilesResponse` / `GetProjectFilesResponse`, https://help.figma.com/hc/en-us/articles/41753150926103-Updates-to-Figma-s-file-management

### B.4 Personal drafts

**Can drafts be enumerated?** The public docs and spec do not describe a Drafts listing or how to obtain its folder ID. In a live Professional team test on 2026-09-26, the **Drafts** breadcrumb in an opened file linked to a `/files/team/:team_id/project/:folder_id` URL. Supplying that ID to `GET /v2/folders/:folder_id/files` returned all 364 files shown in Chrome. The team's `GET /v2/teams/:team_id/folders` response omitted this folder. Treat this as observed behavior, not a documented API guarantee.

**What the help center says**
- Since October 2024, drafts belong to teams. Each Starter or Professional team has its own **Drafts** space.
- On Organization and Enterprise plans, **Drafts** is an org-level space for files you created that are not in a folder.
- From 2025-10-09 the temporary "Drafts to move" tab was removed. Leftover drafts moved automatically into a team's Drafts; if no suitable team existed, Figma **created a new free Starter team** for them.
- Starter plans allow unlimited drafts. Starter drafts can be shared with view access only.
- Sources: https://help.figma.com/hc/en-us/articles/18409526530967-Updates-to-how-drafts-work, https://help.figma.com/hc/en-us/articles/14381406380183-Guide-to-the-file-browser, https://help.figma.com/hc/en-us/articles/1500005554982-Guide-to-files-and-folders

**Official workarounds**
1. **Move drafts into a folder** (file browser: right-click → **Move file…**). They then show up in folder enumeration.
   - **Limit on Starter:** the Starter plan's single folder holds at most 3 Design+Sites files, 3 FigJam and 3 Slides files. Buzz and Make have no file cap. So on Starter this does not scale.
   - Sources: https://help.figma.com/hc/en-us/articles/13838684089751-Starter-plan-overview and https://help.figma.com/hc/en-us/articles/18409526530967
2. **Pass file URLs.** Every file endpoint takes a file key, which the docs say can be parsed from any file URL. A token can read any file the user created or was shared on, and drafts count because the user created them. A "paste file URLs" import is the documented fallback for drafts, "Recents" and files shared directly with the user.
   - Sources: https://developers.figma.com/docs/rest-api/file-endpoints/ and https://developers.figma.com/docs/rest-api/scopes/
3. The help center also mentions **Save local copy** and import to move drafts between teams. That is manual; see section H.

### B.5 figma.com URL formats (as documented)

**Files**, from https://help.figma.com/hc/en-us/articles/1500005554982-Guide-to-files-and-folders:
- Pattern: `https://www.figma.com/<type>/<file_key>/<file-name>?node-id=<a-b>`.
- `<type>` values:
  - `design`: Figma Design (Draw is a tool set inside Design files)
  - `proto`: Design prototypes
  - `board`: FigJam
  - `slides`: Figma Slides
  - `deck`: Slides in presentation view
  - `site`: Figma Sites
  - `buzz`: Figma Buzz
  - `make`: Figma Make
- The file-name segment is cosmetic. Old names still resolve.

**Legacy and generic forms**
- The REST docs use the generic `https://www.figma.com/:file_type/:file_key/:file_name`.
- The spec still shows the legacy `https://www.figma.com/file/{file_key}/{title}`.
- The Embed docs add `?m=dev` (opens in Dev Mode) and give a validation regex. Its file-key part is `[0-9a-zA-Z]{22,128}`, and it notes that new `:file_type` values may appear later. **Accept any type segment.**
- Sources: https://developers.figma.com/docs/embeds/resources/ and https://developers.figma.com/docs/rest-api/file-endpoints/

**Node IDs**
- URLs use a hyphen (`node-id=5-3`). The API uses a colon (`5:3`). Convert hyphen to colon.
- Source: https://developers.figma.com/docs/embeds/resources/

**Branches**
- The help center says every branch link contains a `/branch/` segment plus a unique string for the branch. Source: https://help.figma.com/hc/en-us/articles/360063144053-Guide-to-branching
- Figma's official MCP guide gives the full pattern: `figma.com/design/:fileKey/branch/:branchKey/:name`. **Use `:branchKey` as the file key.** Source: https://github.com/figma/mcp-server-guide/blob/main/skills/figma-code-connect/SKILL.md
- Branching exists only on Organization and Enterprise plans and needs a Full seat.

**Teams and orgs**, from https://developers.figma.com/docs/rest-api/webhooks/:
- Professional plan: team ID follows `/team/`. Example: `https://www.figma.com/files/team/1170245155647481265/`.
- Organization, Enterprise and Government plans: the **organization ID follows `/files/`**. Example: `https://www.figma.com/files/1055436674972719015`.
- Combined org-plus-team form, from the folders docs: `https://www.figma.com/files/<orgId>/team/<teamId>`.
- The Lingo help article shows `www.figma.com/files/xxx/team/{team-id}/xxx?fuid=xxx`.

**Projects and folders**
- The deprecated project-meta docs give `https://www.figma.com/project/:project_id/:project_name`.
- The plan-token docs show allowlist examples: `https://figma.com/files/123456789/project/123`, `https://figma.com/files/123456789/team/456` and `https://figma.com/files/123456789/workspace/789`.
- Since the projects-to-folders rename, old project links still open the matching folder.
- The **new folder URL format is not documented.** Parse both `/project/<id>` and, defensively, `/folder/<id>`, and ask the user to confirm.
- Sources: https://developers.figma.com/docs/rest-api/projects-endpoints/, https://developers.figma.com/docs/rest-api/plan-access-tokens/, https://help.figma.com/hc/en-us/articles/41753150926103

**How a user copies a team URL**, from https://help.figma.com/hc/en-us/articles/10250387712407 (transfer article):
1. Open the file browser. From inside a file, use the Figma menu → **Back to files**.
2. Go to the team page:
   - Professional: click **All folders** in the left sidebar.
   - Organization, or Enterprise without workspaces: **All teams**, then choose the team.
   - Enterprise with workspaces: **All workspaces** → **Your teams** tab → the team.
3. Copy the whole URL from the browser's address bar.

The docs describe this with the browser address bar. How to copy a team URL inside the desktop app is **not documented**. For folders, the folder **Share** modal has **Copy link** (https://help.figma.com/hc/en-us/articles/360038006494).

### B.6 Trashed, deleted or "archived" files

- **Nothing in the REST API covers this.** No trash listing, no restore, no "archived" concept. I checked every REST page and the spec.
- The only related item is the webhook `FILE_DELETE` event. It does not fire for files inside a deleted folder, and webhooks need a public HTTP endpoint and team-admin rights.
- What `GET /v1/files/:key` returns for a trashed file: **not documented**.
- Help center facts:
  - Files in Trash cannot be opened.
  - Trash keeps files until someone restores or permanently deletes them.
  - Each team or org has its own Trash, and Drafts has a "Deleted files" tab.
  - Restoring keeps comments and version history. "Duplicate to drafts" does not.
- Sources: https://help.figma.com/hc/en-us/articles/360047512294-Delete-and-restore-files and https://help.figma.com/hc/en-us/articles/14381406380183

---

## C. File content

### C.1 `GET /v1/files/:key`

Tier **1**, scope `file_content:read`. The `:key` can be a file key or a branch key.

**Query parameters** (docs and spec agree)

| Param | Type | Behavior |
|---|---|---|
| `version` | string | Version ID to fetch. Omit for the current version. |
| `ids` | string | Comma-separated node IDs. Returns only those subtrees plus their ancestor chain. May also include dependencies, such as a local component used by an instance. **Top-level CANVAS nodes are always returned** (a known quirk that may be removed). |
| `depth` | number | Positive integer. `1` = pages only, `2` = pages plus top-level objects. Omit for everything. |
| `geometry` | string | `paths` to include vector data. |
| `plugin_data` | string | Comma-separated plugin IDs and/or `shared`. Fills `pluginData` and `sharedPluginData`. |
| `branch_data` | boolean | Default false. Returns branch metadata. A branch includes the main file's key; a main file lists its branches. |

**Top-level response fields (spec)**
- `name`
- `role`: `owner`, `editor` or `viewer`
- `lastModified`: ISO time
- `editorType`: spec enum is only `figma` or `figjam`
- `thumbnailUrl`
- `version`: string. It increments on every change, so you can use it for change detection.
- `document`: a `DOCUMENT` node
- `components`: map
- `componentSets`: map
- `schemaVersion`: number, default 0
- `styles`: map
- `linkAccess`: string
- `mainFileKey`
- `branches[]` of `{ key, name, thumbnail_url, last_modified }`. The docs also show `link_access` inside each branch.

Required fields per the spec: `name`, `role`, `lastModified`, `editorType`, `version`, `document`, `components`, `componentSets`, `schemaVersion`, `styles`.

Link-share levels: `inherit`, `view`, `edit`, `org_view`, `org_edit`.

Documented errors: 403 (token invalid or expired) and 404 (file not found). The spec adds 400, 429 and 500.

Sources: https://developers.figma.com/docs/rest-api/file-endpoints/ and spec `getFile` / `GetFileResponse`.

### C.2 Product and editor-type support

| Product | `editorType` in `GET /v1/files/:key/meta` (spec enum) | Documented in `GET /v1/files`? |
|---|---|---|
| Figma Design | `figma` | Yes, `figma` |
| Figma Draw | `figma` (Draw is a tool set inside Figma Design files, not a separate file type) | Yes, as Design. The TEXT_PATH and TRANSFORM_GROUP beta nodes are documented for Design and Draw. |
| FigJam | `figjam` | Yes, `figjam` |
| Figma Slides | `slides` | **Not documented.** The GET file enum lacks it. |
| Figma Buzz | `buzz` | **Not documented** |
| Figma Sites | `sites` | **Not documented** |
| Figma Make | `make` | **Not documented** |

- What happens when you call `GET /v1/files` on a Slides, Buzz, Sites or Make file is **not documented**. It could be an error, a partial tree, or a tree with node types not in the spec.
- The "Compare APIs" page describes the REST API as reading Figma design and FigJam files.
- There is no documented REST way to get **Make source code**. Figma documents that only through its MCP server "resources" feature, which is not REST and is out of scope.
- **Design recommendation:**
  - Call `/meta` first.
  - For non-`figma`/`figjam` types, try `GET /v1/files` as best effort, store the raw response or error, and parse unknown node types generically.
- Sources: spec `GetFileMetaResponse` / `GetFileResponse`, https://developers.figma.com/compare-apis/, https://help.figma.com/hc/en-us/articles/31440394517143-Explore-Figma-Draw, changelog 2025-05-07.

### C.3 Node types

From the spec's `Node` discriminator (v0.42.0):
- Structure: `DOCUMENT`, `CANVAS`, `FRAME`, `GROUP`, `SECTION`, `TRANSFORM_GROUP`
- Components: `COMPONENT`, `COMPONENT_SET`, `INSTANCE`
- Shapes and vectors: `BOOLEAN_OPERATION`, `ELLIPSE`, `LINE`, `RECTANGLE`, `REGULAR_POLYGON`, `STAR`, `VECTOR`, `SLICE`, `WASHI_TAPE`
- Text: `TEXT`, `TEXT_PATH`
- FigJam: `STICKY`, `SHAPE_WITH_TEXT`, `CONNECTOR`, `TABLE`, `TABLE_CELL`
- Other: `EMBED`, `LINK_UNFURL`, `WIDGET`

Notes:
- `CANVAS` is a page.
- The docs page also lists `DOCUMENT` through `WASHI_TAPE`, but **omits** `EMBED`, `LINK_UNFURL` and `WIDGET`, which exist only in the spec.
- `TEXT_PATH` and `TRANSFORM_GROUP` are marked beta and subject to change.
- `TABLE`, `TABLE_CELL`, `STICKY`, `SHAPE_WITH_TEXT` and `CONNECTOR` are labelled FigJam nodes.
- **`SLIDE`, `SLIDE_ROW`, `SLIDE_GRID` and `INTERACTIVE_SLIDE_ELEMENT` do not appear in the REST spec or REST docs.** They exist only in the Plugin API docs (SlideNode and related).
- Parse any unknown `type` as a generic node.
- Sources: spec `components.schemas.Node`, https://developers.figma.com/docs/rest-api/file-node-types/, https://developers.figma.com/docs/plugins/api/SlideNode/

### C.4 `GET /v1/files/:key/nodes`

Tier **1**, scope `file_content:read`.

**Parameters**
- `ids`: required, comma-separated.
- `version`
- `depth`: counted from each requested node, not from the root. `1` means direct children.
- `geometry=paths`
- `plugin_data`

**Response**
- File metadata: `name`, `role`, `lastModified`, `editorType`, `thumbnailUrl`, `version`.
- `nodes`: a map from node ID to `{ document, components, componentSets, schemaVersion, styles }`.
- **Values can be `null`**, for example when an ID doesn't exist.
- The docs also show an `err` field, and 400 with `err` naming the bad parameter.

Source: https://developers.figma.com/docs/rest-api/file-endpoints/

Rate-limit note: because Tier 1 is the scarce budget, fetching page by page with `/nodes` costs more Tier-1 calls than one `GET /v1/files`. Use it only for files too large to fetch whole.

### C.5 `GET /v1/files/:key/meta` (added 2025-04-29)

Tier **3**, scope `file_metadata:read`. Accepts a file key or branch key. No query parameters.

**Response: `{ file: {...} }`**
- `name`
- `folder_name`: the name of the containing folder or project. No folder ID.
- `last_touched_at`
- `creator`: a User
- `last_touched_by`: a User
- `thumbnail_url`
- `editorType`: `figma`, `figjam`, `slides`, `buzz`, `sites` or `make`
- `role`
- `link_access`
- `url`: the canonical URL, which shows the product type
- `version`

Required fields: `name`, `last_touched_at`, `creator`, `editorType`. A User is `{ id, handle, img_url }`.

The changelog describes it as the same metadata as GET file, minus the content.

**Use it** as the cheap, Tier-3 "has this file changed?" check: compare `version` before spending a Tier-1 call.

What `folder_name` holds for drafts: **not documented**.

Sources: https://developers.figma.com/docs/rest-api/file-endpoints/, spec `GetFileMetaResponse`, changelog 2025-04-29.

### C.6 Very large files

- There is **no documented size limit or timeout value.**
- **400:** the errors page says a 400 can also mean the request was too big and timed out, and advises requesting fewer and smaller objects.
- **Error message change (changelog 2024-12-05):**
  - The old message said the request had timed out and to try a smaller one.
  - The new message says the request is too large and tells you to filter with query parameters.
  - Figma recommends using `ids` and `depth` to shrink the request.
- **500:** most often caused by very large image renders that time out.
- **Recommended fallback:**
  1. Fetch `depth=1` or `depth=2` for the page list.
  2. Fetch each page (CANVAS) with `?ids=` or through `/nodes`.
  3. Weigh this against the Tier-1 budget.
- Sources: https://developers.figma.com/docs/rest-api/errors/ and https://developers.figma.com/docs/rest-api/changelog/

---

## D. Images

### D.1 `GET /v1/images/:key` (renders)

Tier **1**, scope `file_content:read`. Accepts a file key or branch key.

**Parameters**

| Param | Type | Default | Notes |
|---|---|---|---|
| `ids` | string | required | Comma-separated node IDs. **The maximum number of IDs is not documented.** |
| `scale` | number | not documented | Range **0.01 to 4** |
| `format` | enum | `png` | `jpg`, `png`, `svg`, `pdf` |
| `svg_outline_text` | boolean | true | true = text as outline paths; false = `<text>` elements (may render differently) |
| `svg_include_id` | boolean | false | Adds the layer name as the `id` attribute |
| `svg_include_node_id` | boolean | false | Adds `data-node-id` |
| `svg_simplify_stroke` | boolean | true | Uses stroke attributes instead of `<mask>` where possible |
| `contents_only` | boolean | true | false = include overlapping content; slower |
| `use_absolute_bounds` | boolean | false | Uses the full node dimensions, including when cropped or empty. Useful for text. |
| `version` | string | current | Renders a historical version |

**Limits and behavior**
- Rendered image assets **expire after 30 days**.
- Up to **32 megapixels**; anything larger is scaled down.
- The `images` map can contain **`null`**, meaning that node failed to render. Causes include a nonexistent ID or nothing renderable, such as an invisible or 0%-opacity node.
- Every requested ID is guaranteed to appear in the map.
- Batch several IDs in one call. The rate-limit page recommends exactly this.

**Response**
- Spec: `{ err: null, images: { [nodeId]: url | null } }`.
- The docs also show a `status` field, which is left out when there is no error.

**Errors**
- 400: bad parameter, with `err` naming it.
- 403, 404.
- **500: unexpected rendering error.** The errors page says very large renders can time out and return 500.

**Can a CANVAS (page) node be rendered?** **Not documented either way.** Nothing in the docs, the spec, the node types page or the changelog addresses it.
- Test it. If you get `null`, a 400 or a 500, render the page's top-level children instead.

**What happens for view-only files where the owner turned off the viewers copy/share/export setting?** For the API: **not documented**.

Sources: https://developers.figma.com/docs/rest-api/file-endpoints/, spec `getImages`, https://developers.figma.com/docs/rest-api/errors/

### D.2 `GET /v1/files/:key/images` (image fills)

Tier **2**, scope `file_content:read`. Accepts a file key or branch key. **It has no `version` parameter.**

**What it returns**
- A mapping from image reference to download URL, for every image used in image fills (user-supplied images).
- Match it against `imageRef` values in `Paint` objects from GET file.
- Animated GIFs use `gifRef`, which resolves through the same endpoint per the Paint docs.
- URLs **expire in 14 days or less**.

**Response shape: the docs and spec disagree**
- Docs: `{ "images": { "<imageRef>": "<url>" } }`.
- Spec: `{ error: false, status: 200, meta: { images: { ... } } }`.
- **Handle both.**

**Is the original format or resolution preserved?** **Not documented.**

Sources: https://developers.figma.com/docs/rest-api/file-endpoints/, spec `GetImageFillsResponse`, https://developers.figma.com/docs/rest-api/file-property-types/

S3 or download-host limits for image URLs: **not documented**. The docs don't name the host, and they don't say whether downloading the returned URLs counts against API rate limits.

---

## E. Version history: `GET /v1/files/:key/versions`

Tier **2**, scope `file_versions:read`. Accepts a file key or branch key.

**Parameters (from the spec; the docs page lists none)**
- `page_size`: number, default **30**, maximum **50**.
- `before` / `after`: a version ID to page from. The spec types them as number, even though version IDs are strings elsewhere.
- **Prefer following `pagination.next_page` / `prev_page`.** These are URLs.

**Response**
- `versions[]`
- `pagination: { prev_page?, next_page? }`

**Each version (spec)**
- `id`
- `created_at`
- `label`: string or null
- `description`: string or null
- `user`: a User
- `thumbnail_url`: in the spec only, optional
- Required: `id`, `created_at`, `label`, `description`, `user`.

**Ordering**
- Since 2024-10-22, versions are ordered by creation time. The direction is not stated.
- Paging URLs from before the change stopped working on 2024-11-22.

**Fetching historical content**
- **Confirmed:** `GET /v1/files/:key?version=<id>` fetches a given version. `/nodes` and `/v1/images` also take `version`. The versions endpoint description says you can use the returned info to render a specific version through another endpoint.
- `GET /v1/files/:key/images` and `/comments` have **no** `version` parameter.

**Plan limits (help center)**
- Starter teams can see only **30 days** of version history. Professional, Education and org plans see the full history.
- A help-center tip says people working in Drafts or free Starter teams get up to 30 days, and that upgrading immediately unlocks the full history of existing files. That implies older history is kept but hidden.
- Whether the API's `versions` list obeys the 30-day window: **not documented**.
- Figma also saves automatic checkpoints about every 30 minutes. Whether those appear in the API list: **not documented**.

Sources: https://developers.figma.com/docs/rest-api/version-history-endpoints/, https://developers.figma.com/docs/rest-api/version-history-types/, spec `getFileVersions`, changelog 2024-10-22, https://help.figma.com/hc/en-us/articles/360038006754-View-a-file-s-version-history, https://help.figma.com/hc/en-us/articles/13838684089751

---

## F. Comments

**`GET /v1/files/:key/comments`**
- Tier **2**, scope `file_comments:read`. Accepts a file key or branch key.
- Parameter: `as_md` (boolean) returns comments as markdown where that applies. A false value has been honored since 2024-01-10.
- **No pagination is documented.** The response is simply `{ comments: Comment[] }`.

**Comment fields (spec)**
- `id`
- `client_meta`: one of Vector, FrameOffset, Region or FrameOffsetRegion
- `file_key`
- `parent_id`: present on replies
- `user`
- `created_at`
- `resolved_at`: string or null
- `message`: in the spec, but missing from the docs' type table
- `order_id`: string or null in the spec, Number in the docs
- `reactions[]`: each `{ user, emoji, created_at }`

Replies come back as comments with `parent_id` set.

**`GET /v1/files/:key/comments/:comment_id/reactions`**
- Tier **2**, scope `file_comments:read`.
- Parameter: `cursor`.
- Response: `{ reactions[], pagination{ prev_page, next_page } }`.
- Whether the `reactions` array embedded in each comment is complete: **not documented**. Use this endpoint if you need a guaranteed-complete set.

Sources: https://developers.figma.com/docs/rest-api/comments-endpoints/, https://developers.figma.com/docs/rest-api/comments-types/, spec `getComments` / `getCommentReactions`.

---

## G. Other data

**Components, component sets and styles** (all **Tier 3**; source https://developers.figma.com/docs/rest-api/component-endpoints/)

| Endpoint | Scope | Notes |
|---|---|---|
| `GET /v1/files/:file_key/components` | `library_content:read` | **Main file key only**, since branches can't publish |
| `GET /v1/files/:file_key/component_sets` | `library_content:read` | Main file key only |
| `GET /v1/files/:file_key/styles` | `library_content:read` | Main file key only |
| `GET /v1/teams/:team_id/components` | `team_library_content:read` | Paginated: `page_size` (default 30, **max 1000**), `after` / `before` cursors (mutually exclusive) |
| `GET /v1/teams/:team_id/component_sets` | `team_library_content:read` | Paginated; `page_size` default 30, max not documented |
| `GET /v1/teams/:team_id/styles` | `team_library_content:read` | Paginated; `page_size` default 30, max not documented |
| `GET /v1/components/:key`, `/v1/component_sets/:key`, `/v1/styles/:key` | `library_assets:read` | Single item by key |

Response shape: `{ status, error, meta: { components | component_sets | styles, cursor? } }`.
- Component fields: `key`, `file_key`, `node_id`, `thumbnail_url`, `name`, `description`, `created_at`, `updated_at`, `user`, `containing_frame`.
- Styles add `style_type` and `sort_position`.
- These return **published** library items only. The full component data is in the GET file JSON.

**Variables** (**Enterprise only**; sources https://developers.figma.com/docs/rest-api/variables/ and https://developers.figma.com/docs/rest-api/variables-endpoints/)
- `GET /v1/files/:file_key/variables/local` (branch key OK) and `GET /v1/files/:file_key/variables/published` (main key only).
- Scope `file_variables:read`, **Tier 2**.
- Who can use them:
  - The endpoint pages say full members of Enterprise orgs.
  - The overview says you need a Full seat in an Enterprise org, and guests cannot use the API.
  - The overview's requirements table lists GET as open to any org member with view access.
- The published endpoint omits modes. Use `local` for those.
- Response: `{ status, error, meta: { variables: {...}, variableCollections: {...} } }`.
- Deleted-but-referenced variables carry `deletedButReferenced: true`.
- Error 403 messages include `Limited by Figma plan`, `Incorrect account type` and `Invalid scope`. 401 means an authentication problem.

**Dev resources** (source https://developers.figma.com/docs/rest-api/dev-resources-endpoints/)
- `GET /v1/files/:file_key/dev_resources`. **Main file key only.** Optional `node_ids` parameter.
- Scope `file_dev_resources:read`, **Tier 2**.
- Response: `{ dev_resources: [ { id, name, url, file_key, node_id } ] }`.
- Errors: 400, 401, 403, 404, 429, 500. The error body uses `{ error, status, message }`.

---

## H. Native files (`.fig`, `.jam`, `.deck`, `.buzz`, `.site`, `.make`)

**Via API: not available.**
- No endpoint in the spec or REST docs downloads native files.
- The help center says the formats are proprietary and may change, advises against third-party tools that ask for them, and points tool builders to Figma's official APIs.
- Sources: spec `paths` and https://help.figma.com/hc/en-us/articles/8403626871063-Save-a-local-copy-of-files

**Save local copy** (source https://help.figma.com/hc/en-us/articles/8403626871063-Save-a-local-copy-of-files)
- Products: Figma Design `.fig`, FigJam `.jam`, Figma Slides `.deck`, Figma Buzz `.buzz`, Figma Sites `.site`, Figma Make `.make`.
- Menu path: open the file → **Main menu** → **File** → **Save local copy**. It saves to the downloads folder.
- Plans: any plan.
- The local copy **excludes version history and comments**. Re-importing (drag into the file browser) creates a new, unconnected file whose components become new main components.

**Permissions**
- Anyone with at least `can view` access can save a local copy, **unless** the owner has restricted copying and sharing.
- If **Save local copy** is missing, that restriction is probably on.
- The restriction is the checkbox under **Share → Advanced** that lets viewers copy, share and export from the file. It is on paid plans only, needs `can edit` to change, and is **set per file only**.
- When it is off, can-view users cannot copy layers, duplicate, export assets, or save a local copy.
- Source: https://help.figma.com/hc/en-us/articles/360040045574-Restrict-copying-and-sharing-on-files

**Bulk or admin export: none documented.** I checked: Save a local copy, Duplicate or copy files, Delete and restore files, Guide to files and folders, Transfer a folder or team, Download a list of teams, and "What can I do offline". Admins can **transfer** folders or teams between accounts, but that moves content inside Figma; it is not a local export.

**Rate-limit workaround in the help center**: for Starter-plan files that are rate-limited, Figma suggests saving a local copy and importing it into a paid plan, where higher limits apply. Source: https://help.figma.com/hc/en-us/articles/34963238552855-What-if-I-m-rate-limited

---

## I. Rate limits

Primary source: https://developers.figma.com/docs/rest-api/rate-limits/

**Effective date**: the updated limits have been in effect since **2025-11-17**. PATs are included. Figma reserves the right to change the limits.

**What determines the limit**
1. The user's seat type.
2. The endpoint's tier.
3. **The location and plan of the resource** being requested.

A PAT covers the user's whole account, but a paid plan's limits apply only to files that live in that plan. Files in a Starter plan get Starter limits even if the user has a Full seat elsewhere.

**How usage is counted**
- **PAT**: per user, per plan. "User" means whoever generated the token.
- **OAuth**: per user, per plan, per app. Each app gets its own budget.
- **Plan access token**: per token, per plan.
- The errors page also describes limiting as per user, or per token-owner for OAuth.

**Algorithm**: a leaky bucket. When the bucket is full you get a **429**.

**Table**
- Per the dev docs, limits are per minute unless marked otherwise.
- The Starter column is **merged across both seat rows**, so the same value applies to every seat type.

| Tier / endpoints | Seat | Starter (all seats) | Professional | Organization | Enterprise |
|---|---|---|---|---|---|
| **Tier 1**: GET file, GET file nodes, GET image | View, Collab | **Up to 20/month** | Up to 20/month (dev docs) · **Up to 6/month (help center)** | same as Pro | same as Pro |
| | Dev, Full | (same as above) | **10/min** | **15/min** | **20/min** |
| **Tier 2**: Comments, Dev Resources, Discovery, GET image fills, GET team folders / folder subfolders / folder files, GET team projects / project files, GET local and published variables, Version History, Webhooks | View, Collab | Up to 5/min | Up to 5/min | Up to 5/min | Up to 5/min |
| | Dev, Full | (same) | 25/min | 50/min | 100/min |
| **Tier 3**: Activity Logs, Components & Styles, Developer Logs, GET file metadata, GET folder metadata, Library Analytics, Payments, GET project metadata, Users, POST variables | View, Collab | Up to 10/min | Up to 10/min | Up to 10/min | Up to 10/min |
| | Dev, Full | (same) | 50/min | 100/min | 150/min |

Also: oEmbed is Tier 3, per its own page.

**Conflicts in the official sources**
- **Dev docs table**: Tier-1 View/Collab on paid plans is Up to 20/month.
- **Help-center table**: the same cells say Up to 6/month. Source: https://help.figma.com/hc/en-us/articles/34963238552855-What-if-I-m-rate-limited
- **Prose on both pages** says a Starter-plan file is limited to **up to 6 per month**, even for a Full seat in another plan. Both tables say Starter is Up to 20/month.
- **The dev docs also warn** that View/Collab limits are ceilings that may drop under load; their example is a View seat getting only 2 file requests in a month.
- **Design for the worst case:** about 6 Tier-1 requests per month for Starter-plan resources and for View/Collab seats.
- Whether the monthly budget is per endpoint, per file or per tier, and whether it resets by calendar month or a rolling window: **not documented**.

**Headers on a 429**

| Header | Type | Meaning |
|---|---|---|
| `Retry-After` | integer | Seconds to wait before retrying |
| `X-Figma-Plan-Tier` | enum | Plan of the requested resource: `enterprise`, `org`, `pro`, `starter`, `student` |
| `X-Figma-Rate-Limit-Type` | enum | `low` for Collab and View seats, `high` for Full and Dev seats |
| `X-Figma-Upgrade-Link` | string | Link to `/pricing` or `/settings`, depending on plan and seat |

- No other rate-limit headers are documented, such as "remaining" counts or reset times.
- Figma's guidance: batch requests (many node IDs per GET image), cache, and honor `Retry-After`.
- Suggested design (my inference, not documented):
  - If `Retry-After` is very large, or you get a 429 with `X-Figma-Plan-Tier: starter` or `X-Figma-Rate-Limit-Type: low` on a Tier-1 call, treat it as monthly budget exhaustion.
  - Stop Tier-1 work for that plan, and tell the user which plan or seat caused it.

**S3 or image-URL download limits**: **not documented**.

Other sources: https://developers.figma.com/docs/updates-to-figmas-developer-platform/ and https://developers.figma.com/docs/rest-api/errors/

---

## J. Errors

Sources: https://developers.figma.com/docs/rest-api/errors/, the endpoint pages, spec `components.responses`.

**Body shapes (spec). Handle both.**
1. `{ "status": <number>, "err": "<string>" }`. Used by the file, nodes, images and meta endpoints and the 403/404 of most others.
2. `{ "error": true, "status": <number>, "message": "<string>" }`. Used by the variables and dev-resources endpoints, v1 projects and v2 folders 400s, component 404s, and others.

**Status codes (errors page)**

| Code | Meaning |
|---|---|
| 400 | Invalid or malformed parameters. Can also mean the request was too large and timed out. |
| 403 | The caller lacks permission. **Also returned for plain-HTTP (non-HTTPS) requests.** |
| 404 | The file or resource was not found. |
| 429 | Rate limited. Figma suggests waiting, typically about a minute. |
| 500 | Internal error, most often a very large render timing out. |

The spec and docs also have **401**, described as a missing or incorrect token, on the variables, dev-resources and library analytics endpoints. There is **501** on oEmbed.

**How token and permission problems show up**
- **Invalid or expired token:** most endpoint pages list **403** for an invalid or expired developer or OAuth token. Variables, dev resources and library analytics list **401** instead.
- **Missing scope:**
  - Explicit only in some places: project meta lists 403 when the token lacks `project_metadata:read`.
  - Variables and library analytics give 403 with the message `Invalid scope`.
  - For file endpoints, a missing scope is **not separately documented**; expect 403.
- **No access to the resource:**
  - Folders: 403 when the token has no access to the team or folder; 404 when the team or folder is not found.
  - Components: 403 for insufficient team permission, which may also mean a bad token.
  - Files: **not documented** whether you get 403 or 404. The docs say 404 means the file was not found.
- **Conclusion:** status codes alone cannot tell apart an expired token, a missing scope and lack of access. Keep the `err` or `message` text in logs.
  - Practical check: call `GET /v1/me`. If it also returns 403 or 401, the token is bad or expired. If `/v1/me` succeeds, the problem is scope or access.
  - Note that `/v1/me` itself needs `current_user:read`.

---

## K. Downgrading a plan: what happens (for "archive before downgrade")

Sources: https://help.figma.com/hc/en-us/articles/360046216313-Upgrade-or-downgrade-your-plan, https://help.figma.com/hc/en-us/articles/13838684089751-Starter-plan-overview, https://help.figma.com/hc/en-us/articles/360038006754, https://help.figma.com/hc/en-us/articles/360041061214-Figma-for-Education, https://help.figma.com/hc/en-us/articles/41753150926103

**Mechanics**
- Cancelling a Professional subscription downgrades the team to free **Starter** at the **end of the billing period**.
- Professional features stay available until then. This is the window in which to run the archiver.
- To downgrade an Organization or Enterprise plan, you contact Figma support.

**File limits after downgrade (Starter)**
- The one folder may hold 3 Design+Sites files, 3 FigJam and 3 Slides files. Buzz is uncapped; Make is uncapped but limited by AI credits. Drafts are unlimited.
- If the team is over the limit, Figma **prevents editing** the files.

**Folder limit**
- Starter allows **one folder**. If there are more, Figma **locks the team** and editing stops.
- Nested folders are paid-plan only.

**What a locked team means**, per the Education downgrade FAQ:
- Everyone, verified members included, loses edit access.
- You **can still download files or move them** to another team.
- To unlock, get down to 3 or fewer files, for example by moving files to Drafts.

**Version history**
- Starter shows only **30 days**.
- The help center says upgrading immediately restores the full history of existing files, which implies it is retained but hidden.
- API behavior after downgrade: **not documented**.

**Sites and Make**
- Published Figma Sites are **unpublished** on downgrade.
- Published Make apps stay live on their `figma.site` subdomain, but custom domains are removed.

**API impact (the main reason to archive first)**
- Once the files live in a Starter plan, Tier-1 calls (GET file, nodes and images) fall to a **monthly** cap of 20 or 6 for **every** seat type, as described in section I.
- Before the downgrade, a Full or Dev seat on Professional gets 10/min for Tier 1.
- Drafts in that team are in the same plan, so they fall to the same cap.

---

## 12. Documentation and spec discrepancies to code around

1. **Image-fills response shape:** docs show top-level `images`; the spec shows `meta.images` inside `{error, status, meta}`.
2. **GET image response:** docs show `{err, images, status}`; the spec shows `{err: null, images}`.
3. **Project `id` type:** Number in the docs type page, string in the spec.
4. **`order_id` type:** Number in the docs, string or null in the spec. The docs also omit `message` from Comment.
5. **Node types:** the docs page omits `EMBED`, `LINK_UNFURL` and `WIDGET`, which are in the spec.
6. **v1 project files:** the spec schema has no `branches`, even though `branch_data` exists. The v2 folder files schema has `branches`.
7. **`/v2/folders/:id/meta`:** the spec's security omits `PersonalAccessToken`.
8. **Rate limits:** Tier-1 monthly caps differ, 20 vs 6 (see section I).
9. **`mainFileKey`:** the spec's description of it is inconsistent. The docs say it is present when the file is a branch.
10. **Branches in GET file:** the docs include `link_access` in each `branches[]` item; the spec does not.
11. **Spec lag:** the spec (0.42.0, 2026-08-11) predates the 2026-09-17 changelog entry (`VariableComposedColor`), so the spec can trail the docs.

---

## 13. Pages checked

**REST docs** (https://developers.figma.com/docs/rest-api/…)
- Introduction
- authentication, personal-access-tokens, plan-access-tokens, oauth-apps, republish-oauth-apps, scopes
- rate-limits, errors, changelog
- files, file-endpoints, file-node-types, file-property-types
- folders-endpoints, folders-types, projects-endpoints, projects-types
- version-history-endpoints, version-history-types
- comments-endpoints, comments-types
- component-endpoints
- variables, variables-endpoints
- dev-resources-endpoints
- users-endpoints, users-types
- webhooks, oembed-endpoints

**Other developers.figma.com pages**
- https://developers.figma.com/docs/updates-to-figmas-developer-platform/
- https://developers.figma.com/docs/embeds/resources/
- https://developers.figma.com/compare-apis/
- https://developers.figma.com/docs/figma-mcp-server/bringing-make-context-to-your-agent/

**Spec**
- https://raw.githubusercontent.com/figma/rest-api-spec/main/openapi/openapi.yaml (v0.42.0)

**help.figma.com** articles by ID
- 8085703771159 (PATs)
- 1500006061462 (account settings)
- 18409526530967 (drafts changes)
- 8403626871063 (save local copy)
- 360040045574 (restrict copying)
- 14381406380183 (file browser)
- 360047512294 (delete and restore)
- 1500005554982 (files and folders, URL structure)
- 360063144053 (branching)
- 10250387712407 (transfer; how to copy a team URL)
- 7254146229527 (Lingo; team ID in URL)
- 360046216313 (upgrade or downgrade)
- 13838684089751 (Starter plan)
- 360038006754 (version history)
- 41753150926103 (projects to folders, Aug 2026)
- 34963238552855 (rate-limited)
- 360041061214 (Education; locked teams)
- 31440394517143 (Figma Draw)
- 360038006494 (folders)
- 18527655973015 (teams CSV)
- 360038511533 (duplicate)
- 360040328553 (offline)

**Other official repo**
- https://github.com/figma/mcp-server-guide (branch URL pattern)
