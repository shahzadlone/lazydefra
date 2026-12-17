# LazyDefra roadmap

## Initial release scope

- Manage local and remote profiles, validate workspaces, switch targets without crossing output streams, and refuse free-form operations on read-only profiles.
- Start and stop owned local processes, display recent activity, and leave external nodes alone on quit.
- Browse collection definitions, preview documents, inspect active peers and run one-line GraphQL and DefraDB client commands with review and per-node history.

Release exercise: follow the [two-node walkthrough](../README.md#try-two-local-nodes), switch nodes during a request, disconnect a node and refresh, then quit. A failed endpoint must not freeze input or replace another node's output. Verify terminal restoration and process cleanup.

## Next milestones (not shipped)

| Milestone | User workflow | Acceptance criterion |
| --- | --- | --- |
| Data explorer | Search, page and edit documents, inspect indexes and commit history | Traverse a large collection without loading it all; preview a patch and compare the committed result with its previous version. |
| Query workspace | Edit multiline operations with variables, completion, saved queries and explain plans | Save a named query, reopen it on another compatible node, and cancel a subscription without losing the editor buffer. |
| Replication lab | Manage hubs, peers, subscriptions and replicators; visualize topology | Run three isolated nodes, disconnect one, change data and compare document heads after reconnection. Distinguish unavailable evidence from confirmed convergence. |
| Identity and operations | Choose keyring identities, inspect ACP, manage backups and storage | Show the acting identity and target at confirmation, test access with two identities, and restore a backup into a fresh node. |
| Workspace automation | Group nodes, customize bindings, compare results and run reviewed actions across a selection | Preview every target, exclude read-only nodes from writes, and display per-node results without silently retrying failures. |

For each milestone, test against a pinned release and current upstream, add regression cases for divergent wire formats, exercise the keyboard path in a PTY, and update both manuals when options or controls change.
