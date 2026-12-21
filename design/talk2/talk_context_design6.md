# **VFS Process Monitor and Task Scheduler**

Extend the RLM runtime with a compact process-management subsystem exposed through three VFS commands:

- `ps` — inspect active and recently completed tasks.
- `kill` — cancel a running or scheduled task.
- `sched` — create, inspect, and cancel scheduled work.

The scheduler should use a common `Task` abstraction for all work, including recursive `request` calls, shell scripts, and scheduled `.txt` request files.

The central design principle is: **every unit of asynchronous work is a Task with an identity, lifecycle, execution state, and cancellation mechanism.** The process monitor and scheduler operate on that common abstraction.

## **1. Scheduling engine:&#x20;**`periodically`

Use the Rust crate [periodically](https://docs.rs/periodically/latest/periodically/?utm_source=chatgpt.com) as the scheduling engine, with its Tokio integration and optional cron support.

It provides:

- Interval schedules.
- One-shot schedules.
- Cron schedules through its optional `cron` feature.
- Synchronous and asynchronous task registration.
- Task identifiers and cancellation.
- A schedule abstraction that can calculate subsequent executions.
- Tokio runtime integration.

Its scheduler allows a task's execution logic to remain separate from its scheduling policy. That fits this architecture well.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://docs.rs\&sz=32)

Rust+2



Recommended dependency configuration:

```
[dependencies]
tokio = { version = "1", features = ["full"] }
periodically = { version = "0.2", features = ["full"] }
```

Use `periodically` for triggering work, but keep your own process registry and task lifecycle manager. Its cancellation API stops future scheduling; it does not guarantee that an already-running task is interrupted. The application must implement cooperative cancellation itself.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://docs.rs\&sz=32)

Rust



## **2. Task abstraction**

Define one application-level abstract base class (Rust trait) for all executable work.

```
#[async_trait]
pub trait Task: Send + Sync {
    fn id(&self) -> TaskId;
    fn name(&self) -> &str;
    fn kind(&self) -> TaskKind;

    async fn run(
        &self,
        context: TaskContext,
    ) -> Result<TaskOutput, TaskError>;

    async fn cancel(&self);
}
```

The trait describes an executable task, not its schedule. Scheduling is managed separately.

### **Task types**

```
pub enum TaskKind {
    Request,
    Shell,
    Scheduled,
    System,
}
```

`Scheduled` describes the origin of work, while `Request` and `Shell` describe the execution type. In implementation, keep these as separate metadata dimensions if a scheduled shell or scheduled request needs to retain its original type.

### **Request subclass**

`Request` implements `Task`:

```
pub struct Request {
    id: TaskId,
    prompt: String,
    context: String,
    output: String,
    model: ModelSelector,
    cancellation: CancellationToken,
}
```

Its `run()` method invokes the inner LLM, captures the result, and returns it to the outer runtime.

Other implementations:

```
Task
 ├── Request
 ├── ShellTask
 └── SystemTask
```

A scheduled item is a schedule definition that references a task specification. Each execution creates a task instance with its own process ID. This distinction is important: a cron entry can remain scheduled while individual executions start and finish.

## **3. Process lifecycle**

Every task instance passes through a defined lifecycle.

**Created**

**Queued**

**Running**

Completed

Failed

Cancelled

Additional scheduler states:

- `Scheduled`: waiting for a future time.
- `Paused`: temporarily prevented from executing.
- `Cancelling`: cancellation requested, awaiting task cooperation.
- `TimedOut`: execution exceeded its configured limit.

A recurring schedule has its own lifecycle independent of the task instances it launches.

## **4. Process monitor:&#x20;**`ps`**&#x20;and&#x20;**`kill`

The process monitor is a VFS-native interface to the runtime task registry.

### `ps`**&#x20;command**

Show running, queued, scheduled, and recently completed tasks.

```
ps
ps -a
ps -r
ps -s
ps -f
ps -p T1042
ps -t request
```

| Flag      | Meaning                        |
| --------- | ------------------------------ |
| No flags  | Running and queued tasks       |
| `-a`      | All tasks, including scheduled |
| `-r`      | Running tasks only             |
| `-s`      | Scheduled entries              |
| `-f`      | Full task details              |
| `-p ID`   | Inspect one task               |
| `-t TYPE` | Filter by task type            |

Example:

```
$ ps -a

PID     TYPE       STATE       PROGRESS   ELAPSED
T1042   request    running     65%        00:18
T1043   shell      running     3/5        00:04
T1044   request    queued      --         --
T1045   request    scheduled   14:30      --

4 tasks: 2 running, 1 queued, 1 scheduled
```

For requests, progress can be derived from lifecycle events, model-call status, and completed stages. Do not invent a percentage when the model provider cannot report meaningful progress; display the current stage instead.

Example detailed view:

```
$ ps -p T1042

ID:          T1042
TYPE:        request
STATE:       running
NAME:        Analyze RDF versioning
MODEL:       strong
STARTED:     14:12:03
ELAPSED:     00:18
STAGE:       reasoning
PARENT:      T1001
CANCELABLE:  yes
```

### `kill`**&#x20;command**

```
kill T1042
kill T1042 --force
kill T1042 --reason "No longer needed"
kill --all --type shell
```

Behavior:

- Default: request cooperative cancellation.
- `--force`: terminate the execution wrapper or abort its task future where safe.
- `--reason`: attach a cancellation reason to the task record.
- `--all`: cancel matching tasks, subject to permission checks.

For LLM requests, cancellation should propagate to the model HTTP request if the backend supports it. Otherwise, stop awaiting the result and discard late responses.

For shell tasks, cancel the process group and its children, not just the parent shell.

Never let `kill` terminate protected runtime services or the scheduler itself through ordinary task IDs.

## **5. Scheduler command:&#x20;**`sched`

The scheduler supports three timeframes:

| Timeframe | Meaning                               | Example                |
| --------- | ------------------------------------- | ---------------------- |
| `cron`    | Repeated execution                    | Every weekday at 09:00 |
| `at`      | Execute once at a specified date/time | December 22 at 14:30   |
| `in`      | Execute once after a duration         | In 15 minutes          |

### **Command syntax**

```
sched add cron "EXPRESSION" PATH
sched add at "DATETIME" PATH
sched add in DURATION PATH

sched list
sched list --all
sched show SCHED_ID
sched cancel SCHED_ID
sched cancel --all
```

Examples:

**Cron: recurring shell script**

```
sched add cron "0 9 * * 1-5" /scripts/daily-review.sh
```

**At: one-time shell script**

```
sched add at "2026-12-22 14:30" /scripts/report.sh
```

**In: delayed shell script**

```
sched add in 15m /scripts/cleanup.sh
```

**Cron: recurring request**

```
sched add cron "0 8 * * 1" /requests/weekly-review.txt
```

**At: one-time request**

```
sched add at "2026-12-23 10:00" /requests/project-analysis.txt
```

**In: delayed request**

```
sched add in 30m /requests/summarize.txt
```

The scheduler determines the task type from the VFS resource:

- `.sh` or another configured shell-script extension: execute as a `ShellTask`.
- `.txt`: create and execute a `Request` using the file contents as its prompt.

Do not use the executable permission bit. The scheduler explicitly opens the file and passes its contents to the internal shell interpreter. Script execution must still be sandboxed.

### **Listing scheduled items**

```
$ sched list

ID       WHEN          NEXT RUN             TYPE      TARGET
S001     cron          Mon 09:00             shell     daily-review.sh
S002     at            Dec 22 14:30          shell     report.sh
S003     in            00:15:00             shell     cleanup.sh
S004     cron          Mon 08:00             request   weekly-review.txt
S005     at            Dec 23 10:00          request   project-analysis.txt

5 scheduled items
```

A scheduled entry is not the same thing as a running process. `sched list` reports schedule definitions; `ps` reports their active execution instances as well.

### **Cancellation**

```
sched cancel S004
```

Cancels future executions and removes the schedule definition. If an execution is already running, it remains a separate process and can be cancelled with `kill`.

Use:

```
sched cancel S004 --running
```

to cancel both the schedule and its currently active child executions.

## **6. Script and request file execution**

The VFS should expose two kinds of executable content.

### **Shell scripts**

Example:

```
$ cat /scripts/daily-review.sh

echo "Starting daily review"

cat /conversation/summary
cat /goals/active

echo "Review complete"
```

Execution:

```
sched add cron "0 9 * * 1-5" /scripts/daily-review.sh
```

The runtime:

1. Reads the script from the VFS.
2. Creates a `ShellTask`.
3. Runs it through the embedded shell interpreter.
4. Captures stdout, stderr, exit code, and execution events.
5. Registers the execution with the process monitor.

No `chmod`, executable bit, or host filesystem execution is required.

Scripts should use the semantic VFS, not gain unrestricted host shell access. Provide command allowlists, execution timeouts, resource limits, and path permissions.

### **Request files**

Example:

```
$ cat /requests/weekly-review.txt

Review the current project goals and recent decisions.

Identify:
- Progress since the previous review.
- Unresolved technical decisions.
- Risks and dependencies.
- Recommended next actions.

Return a concise report.
```

Execution:

```
sched add cron "0 8 * * 1" /requests/weekly-review.txt
```

The runtime:

1. Reads the `.txt` file.
2. Creates a `Request` task.
3. Uses its contents as the request prompt.
4. Supplies the current context and permitted VFS resources.
5. Invokes the inner LLM.
6. Captures the response and records task completion.

A request file should be treated as a task template. Each execution gets a fresh task ID and a snapshot of the input content and relevant context.

For more sophisticated workflows, the file can optionally support simple front matter:

```
---
model: strong
output: report
timeout: 10m
---
```

The remaining text becomes the request prompt. Plain `.txt` files remain valid without front matter.

## **7. Scheduling model**

Separate the schedule definition from the task execution.

```
ScheduleEntry
  |
  +-- Schedule: Cron / At / In
  |
  +-- TaskSpec: Shell / Request
  |
  +-- Scheduler ID
  |
  +-- Next execution
  |
  +-- Execution history
         |
         +-- Task T1042
         +-- Task T1088
         +-- Task T1124
```

For example, a weekly cron request has one schedule ID, but each weekly invocation produces a new `Request` task ID.

### **Schedule types**

```
pub enum ScheduleSpec {
    Cron {
        expression: String,
        timezone: String,
    },
    At {
        datetime: DateTime<Utc>,
    },
    In {
        duration: Duration,
    },
}
```

`In` is resolved into an absolute due time when registered. `At` is parsed and normalized to UTC. `Cron` retains its timezone so future executions can be calculated correctly across daylight-saving changes.

For cron, define whether the expression has five or six fields and document the convention. I recommend supporting six fields (including seconds) internally, with five-field input optionally accepted as minute-based cron.

### **Scheduled task specification**

```
pub enum TaskSpec {
    Shell {
        path: VfsPath,
    },
    Request {
        path: VfsPath,
        model: ModelSelector,
    },
}
```

The scheduler stores the path and type rather than permanently storing the file contents. At each execution it reads a versioned snapshot of the file, so edits to a script or request template affect future executions but not already-running ones.

## **8. VFS layout**

Add two new top-level directories: `/process` and `/scheduler`.

```
/
├── genome/
├── conversation/
├── relationship/
├── goals/
├── knowledge/
├── projects/
│
├── scripts/
│   ├── daily-review.sh
│   ├── cleanup.sh
│   └── report.sh
│
├── requests/
│   ├── weekly-review.txt
│   └── project-analysis.txt
│
├── process/
│   ├── active/
│   ├── completed/
│   ├── failed/
│   └── stats
│
├── scheduler/
│   ├── entries/
│   ├── history/
│   └── status
│
└── runtime/
    ├── capabilities/
    ├── policies/
    └── diagnostics/
```

These are semantic VFS directories, not necessarily physical directories.

### **Process information**

Example:

```
$ lsinfo /process

active/
  Currently running and queued task instances.

completed/
  Recently completed task instances.

failed/
  Failed task instances and error details.

stats
  Aggregate process statistics.
```

### **Scheduler information**

```
$ lsinfo /scheduler

entries/
  Registered cron, at, and in schedules.

history/
  Historical schedule executions.

status
  Scheduler health and execution statistics.
```

The `ps`, `kill`, and `sched` commands are native VFS commands backed by runtime APIs. They should not require shell scripts.

## **9. Rust implementation architecture**

```
src/
├── main.rs
├── runtime.rs
├── prompt.rs
│
├── tools/
│   ├── bash.rs
│   ├── data.rs
│   └── request.rs
│
├── tasks/
│   ├── mod.rs
│   ├── task.rs
│   ├── request.rs
│   ├── shell.rs
│   ├── context.rs
│   ├── registry.rs
│   ├── lifecycle.rs
│   └── cancellation.rs
│
├── process/
│   ├── mod.rs
│   ├── ps.rs
│   ├── kill.rs
│   ├── monitor.rs
│   └── events.rs
│
├── scheduler/
│   ├── mod.rs
│   ├── engine.rs
│   ├── commands.rs
│   ├── schedule.rs
│   ├── cron.rs
│   ├── persistence.rs
│   └── dispatcher.rs
│
├── vfs/
│   ├── filesystem.rs
│   ├── lsinfo.rs
│   ├── resolver.rs
│   └── interpreter.rs
│
├── rdf/
│   ├── store.rs
│   ├── tree.rs
│   └── validation.rs
│
├── context/
│   ├── ogham.rs
│   └── continuity.rs
│
└── models/
    └── client.rs
```

### **Core Rust types**

```
pub type TaskId = String;
pub type ScheduleId = String;

pub struct TaskContext {
    pub id: TaskId,
    pub parent_id: Option<TaskId>,
    pub cancellation: CancellationToken,
    pub vfs: VfsHandle,
    pub model: ModelHandle,
}

pub enum TaskState {
    Created,
    Queued,
    Running,
    Cancelling,
    Completed,
    Failed,
    Cancelled,
    TimedOut,
}

pub struct TaskStatus {
    pub id: TaskId,
    pub name: String,
    pub kind: TaskKind,
    pub state: TaskState,
    pub parent_id: Option<TaskId>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub progress: Option<f32>,
    pub stage: Option<String>,
}
```

Use `CancellationToken` from Tokio's cancellation-token support (or `tokio-util`) to propagate cancellation to nested operations.

## **10. Periodically integration**

Use an adapter between the application `Task` trait and the scheduling library.

```
Application Task
       |
       v
TaskDispatcher
       |
       +-- Create task instance
       +-- Register with ProcessRegistry
       +-- Execute asynchronously
       +-- Report lifecycle events
       +-- Record result
       |
       v
periodically Scheduler
```

The application `Task` trait should remain independent of `periodically::Task`. This prevents coupling the process abstraction to the scheduler library.

Use `Scheduler::tokio_scheduler_with_current()` to integrate with the existing Tokio runtime, and register recurring and one-shot adapters with the appropriate schedule types. The crate offers `IntervalSchedule`, `OneShot`, and `CronSchedule` behind its cron feature.&#x20;

[image](https://www.google.com/s2/favicons?domain=https://docs.rs\&sz=32)

Rust+1



One important implementation detail: `periodically` serializes executions of an individual registered scheduled task. That is useful as a default no-overlap policy. If overlapping executions are explicitly enabled, have the scheduler callback dispatch independent application task instances through your own bounded Tokio task executor.

I recommend these execution policies:

| Policy    | Behavior                                                       |
| --------- | -------------------------------------------------------------- |
| `skip`    | Skip an occurrence if the previous execution is still running. |
| `queue`   | Queue the next occurrence.                                     |
| `allow`   | Permit concurrent instances.                                   |
| `replace` | Cancel the previous instance before starting another.          |

Default to `skip` for cron jobs to avoid accidental accumulation.

## **11. Persistence and recovery**

Store schedule definitions in RDF, not only in scheduler memory.

Example conceptual representation:

```
scheduler.entry/S001
  type: CronSchedule
  expression: "0 9 * * 1-5"
  timezone: "America/New_York"
  target: "/scripts/daily-review.sh"
  task_type: shell
  enabled: true
  overlap: skip

scheduler.entry/S004
  type: CronSchedule
  expression: "0 8 * * 1"
  target: "/requests/weekly-review.txt"
  task_type: request
  model: strong
  enabled: true
  overlap: skip
```

Persist:

- Schedule definition and enabled state.
- Task type and target VFS path.
- Last execution and next execution.
- Execution history and results.
- Retry policy and concurrency policy.
- Timezone and missed-execution policy.

On restart:

1. Load enabled schedules from RDF.
2. Revalidate their target files and permissions.
3. Recalculate the next execution time.
4. Re-register schedules.
5. Mark previously running tasks as interrupted.
6. Apply the configured missed-execution policy.

Do not automatically replay every missed cron execution. Default to skipping missed occurrences, with optional `once` catch-up for tasks where recovery is desirable.

## **12. Implementation phases**

| Phase | Deliverable                                                      |
| ----- | ---------------------------------------------------------------- |
| 1     | Task trait, TaskRegistry, lifecycle states, cancellation         |
| 2     | `ps` and `kill`, process events, task status in VFS              |
| 3     | Scheduler engine with `periodically`, cron, at, and in           |
| 4     | `sched` commands, persistent schedules, restart recovery         |
| 5     | ShellTask execution through VFS interpreter                      |
| 6     | Scheduled `.txt` requests, Request subclass, execution history   |
| 7     | Retry policies, concurrency controls, monitoring and diagnostics |

## **Final architecture**

**Outer LLM**

Three existing tools: bash · data · request

**Semantic VFS**

**ps**

Monitor

**kill**

Cancel

**sched**

Schedule

**Task Runtime**

Task trait · Request · ShellTask · TaskRegistry · Cancellation · ProcessMonitor

**periodically**

Cron · At · In · Dispatch

**Task Executor**

LLM · VFS Shell · Tokio

**Oxigraph**

Persistent task state · Schedule definitions · Execution history

**My main recommendation:** Keep the scheduler, process monitor, and task executor as separate components sharing one `TaskRegistry`. This gives you a compact process-management environment inside the VFS without making `request` responsible for scheduling, process tracking, or cancellation.
