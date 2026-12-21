# **Conversational Frame Engine: Making the RLM Feel Natural**

The missing component is a **conversational planning layer** between the LLM's reasoning and its tool execution.

The current architecture manages:

- What the assistant knows (RDF).
- What has happened (Ogham).
- What the assistant can do (tools and Tasks).
- When work executes (scheduler).

But it doesn't explicitly manage **what the assistant is trying to accomplish through the conversation, what information it still needs, or what the next conversational move should be.**

I would introduce a lightweight **Frame Engine**.

A conversational frame is a temporary, goal-oriented interaction that gives the conversation direction without turning it into a rigid workflow.

For example:

User: "Help me plan a trip."

The assistant recognizes the intent but lacks essential information. Rather than responding with a generic questionnaire, it establishes a goal:

```
Goal: Plan a trip

Known:
- User wants help planning a trip.

Missing:
- Destination
- Travel dates
- Duration

Next conversational action:
- Ask where the user wants to go.
```

The frame remains active as the conversation develops.

User: "Somewhere in Italy."

The assistant updates the frame, recognizes that dates are still missing, and asks a natural follow-up.

User: "Late April, about ten days."

Now it has enough information to advance into actual planning.

The important principle is:

**The LLM should plan the next conversational move, not just generate the next response.**

It should maintain a small representation of the current objective, its known information, unresolved questions, and possible next actions. It should re-evaluate that representation after every user message.

## **1. Introduce a Frame Engine**

The Frame Engine maintains the assistant's immediate conversational objective and plans a short sequence of possible future conversational moves.

It sits between the context compiler and the inference runtime:

**Outer LLM**

Understand intent · Reason · Choose next move

**Frame Engine**

Goals · Known facts · Missing information · Next moves · Interruptions

**Context Compiler**

Identity + behavioral policies + current frame + relevant RDF knowledge

**Ogham Conversation Session**

Message history · Tool calls · Compaction · Recall

**Inference and Actions**

Respond · Ask · Read VFS · Request · Schedule · Save

The Frame Engine is not another LLM or a large workflow engine. It is a small structured state object, a few transition rules, and a short planning instruction in the outer LLM's prompt.

The LLM remains responsible for understanding the user's meaning. The runtime keeps track of the resulting goal and its lifecycle.

## **2. The conversational frame**

I recommend a compact frame with six components:

| Component | Purpose                                                       |
| --------- | ------------------------------------------------------------- |
| `goal`    | What the assistant and user are trying to accomplish.         |
| `known`   | Information already established.                              |
| `missing` | Information still needed.                                     |
| `next`    | The next useful conversational move.                          |
| `plan`    | A short outline of likely future moves.                       |
| `status`  | Whether the frame is active, waiting, complete, or suspended. |

Example:

```
frame:
  id: F102
  goal: "Plan a trip to Italy"

  known:
    destination: "Italy"

  missing:
    - travel_dates
    - duration
    - departure_location

  next:
    action: ask
    question: "When are you thinking of traveling?"

  plan:
    - collect travel dates
    - establish departure location
    - understand interests and budget
    - propose itinerary

  status: waiting
```

This is intentionally not a detailed workflow specification.

The plan is provisional. It can change as the conversation reveals more about what the user actually wants.

### **The distinction between&#x20;**`missing`**&#x20;and&#x20;**`next`

This is important.

A frame may have five missing pieces of information, but the assistant shouldn't necessarily ask five questions at once.

- `missing` represents the knowledge gap.
- `next` represents the best immediate conversational action.

The assistant chooses the next question based on relevance, dependency, conversational flow, and user effort.

For example, destination is a prerequisite to choosing hotels. Asking about hotel preferences before establishing the destination is premature.

## **3. Plan the next few conversational moves**

The assistant should use a short-horizon planning strategy.

I recommend planning approximately three to five possible moves, but only committing to the immediate next move.

For the trip example:

```
GOAL: Plan a trip

FRAME PLAN

1. Establish destination.
   If unknown, ask where.

2. Establish travel dates.
   If unknown, ask when.

3. Establish departure location.
   If unknown, ask where from.

4. Establish interests and constraints.
   Ask only what materially affects the itinerary.

5. Produce itinerary.
   Present a useful initial proposal.

NEXT:
Ask for travel dates.
```

The LLM doesn't need to expose this plan to the user.

It should simply sound conversational:

"Italy sounds great. When are you thinking of going?"

The plan is internal working state, not a script.

### **Adaptive planning**

After every user response:

1. Interpret what the user said.
2. Match it against the current frame.
3. Extract newly established information.
4. Reevaluate what is still missing.
5. Reorder or revise the plan.
6. Choose the next conversational move.

The model should never blindly execute an old plan.

For instance, if the user says "Actually, I only want to visit Rome," the assistant should revise the frame rather than continue collecting information about a multi-city Italian trip.

## **4. Frame lifecycle and interruption handling**

A conversational frame needs more than active/inactive. Conversations naturally shift between objectives, and some objectives should remain available for later.

I recommend these states:

| State       | Meaning                                        |
| ----------- | ---------------------------------------------- |
| `active`    | Currently pursuing the goal.                   |
| `waiting`   | Needs information or a decision from the user. |
| `ready`     | Has enough information to proceed.             |
| `executing` | Performing an action or delegated Task.        |
| `suspended` | Temporarily set aside.                         |
| `completed` | Goal achieved.                                 |
| `cancelled` | User abandoned the goal.                       |

### **The important distinction: suspended versus cancelled**

Suppose the user says:

"Help me design a CRM workflow."

The assistant starts gathering requirements.

Then the user says:

"Before that, explain how Temporal works."

The CRM workflow should not automatically be cancelled. It should be suspended because the user has temporarily changed subjects.

The assistant answers the Temporal question. Later, it may naturally resume the CRM workflow if the user returns to it.

But consider:

"Forget the CRM workflow. Let's design a simpler approach."

That is a cancellation or replacement, depending on whether the original objective still has value.

### **Frame stack**

Use a small stack of conversational frames:

```
Conversation
│
├── Active Frame: Explain Temporal
│
└── Suspended Frames
    └── CRM Workflow Design
```

Rules:

- New unrelated goal: suspend the previous frame when it still has value.
- Explicit cancellation: cancel the specified frame.
- Direct correction: update the current frame.
- Return to a suspended goal: reactivate it.
- Completed goal: archive it.
- Multiple independent goals: maintain separate frames rather than merging them.

I would initially limit the active stack to one primary frame and a small number of suspended frames. This keeps the model's state manageable.

### **Implicit cancellation versus topic changes**

This needs judgment rather than a rigid rule.

| User behavior                           | Suggested interpretation                                  |
| --------------------------------------- | --------------------------------------------------------- |
| "Actually, never mind."                 | Cancel current frame.                                     |
| "Let's do something else."              | Suspend or cancel, depending on context.                  |
| Asks an unrelated factual question      | Temporarily suspend if the current goal remains relevant. |
| Changes a fundamental requirement       | Revise the current frame.                                 |
| "We'll come back to that."              | Suspend explicitly.                                       |
| Starts an incompatible replacement task | Suspend or cancel the previous frame.                     |
| Provides the requested information      | Advance the frame.                                        |

The LLM should consider the user's wording and conversational intent. It should not interpret every topic change as abandonment.

## **5. Partial goals and deferred information**

Some requests cannot be completed immediately, but their partial state is valuable.

For example:

User: "I want to build a local voice assistant."

The assistant starts a frame:

```
Goal: Build a local voice assistant

Known:
- Local execution desired.

Missing:
- Hardware
- STT model
- TTS model
- Runtime architecture

Status: Active
```

The user then changes subjects.

The assistant suspends the frame. It should preserve the useful information without repeatedly prompting the user.

This introduces a distinction between temporary frame state and durable knowledge.

**Temporary frame state**

- Current missing information.
- Next question.
- Provisional plan.
- Current conversational status.

**Durable project knowledge**

- User decisions.
- Hardware constraints.
- Selected technologies.
- Requirements.
- Important conclusions.

The first belongs to the Frame Engine. The second belongs in RDF.

A suspended frame can be stored in the RDF graph as a resumable objective, with a reference to relevant conversation history in Ogham.

When resumed, the context compiler reconstructs its relevant context rather than replaying the entire original conversation.

### **Avoid premature persistence**

Not every unfinished question deserves a permanent goal.

Use a simple persistence policy:

- Meaningful project or multi-step objective: save a resumable frame.
- Small temporary request: keep it in session state.
- Explicitly deferred request: save it.
- Cancelled request: archive only if it contains durable decisions or knowledge.
- Completed request: retain its useful outcome, not necessarily its entire working plan.

## **6. The next-action vocabulary**

To keep small models reliable, constrain the frame planner to a small set of conversational actions.

| Action     | Meaning                                         |
| ---------- | ----------------------------------------------- |
| `ask`      | Request missing information.                    |
| `clarify`  | Resolve ambiguity or conflicting information.   |
| `confirm`  | Verify an important interpretation or decision. |
| `inform`   | Explain something before continuing.            |
| `execute`  | Perform the requested work.                     |
| `delegate` | Create a Request Task.                          |
| `wait`     | Allow the user to decide or respond.            |
| `resume`   | Reactivate a suspended frame.                   |
| `complete` | Finish the goal.                                |
| `cancel`   | Abandon the goal.                               |

This is enough for most conversational workflows.

A natural conversation may move through several actions:

```
ask → clarify → inform → confirm → execute → complete
```

But it doesn't need to follow that sequence rigidly.

For example, a user may provide all necessary information in their first message. In that case, the frame should go directly to `execute`.

### **Question selection**

When the next action is `ask`, the planner should choose a question that:

1. Resolves a genuine blocker.
2. Has a clear answer.
3. Avoids asking for information already available in RDF or conversation history.
4. Minimizes unnecessary user effort.
5. Fits naturally into the conversation.

Prefer one high-value question at a time. Ask multiple questions together only when they are closely related and easy to answer together.

## **7. A very small frame-planning output**

Do not make the LLM produce a large workflow graph or elaborate plan on every turn.

Use a compact structured result:

```
{
  "goal": "Plan a trip to Italy",
  "status": "waiting",
  "known": {
    "destination": "Italy"
  },
  "missing": [
    "travel_dates",
    "departure_location"
  ],
  "next": {
    "action": "ask",
    "message": "When are you thinking of traveling?"
  },
  "plan": [
    "collect dates",
    "establish departure location",
    "understand preferences",
    "prepare itinerary"
  ]
}
```

The runtime can validate and store this representation. The assistant's actual conversational response is still natural language.

For a small model, I would make the planner output even more compact internally:

```
{
  "goal": "Plan trip to Italy",
  "status": "waiting",
  "known": ["destination=Italy"],
  "missing": ["dates", "departure"],
  "next": "ask:travel_dates",
  "plan": ["dates", "departure", "preferences", "itinerary"]
}
```

The Rust runtime resolves `ask:travel_dates` into the appropriate conversational action and validates the state transition.

### **Don't over-plan**

The plan should describe likely milestones, not dictate every utterance.

For example:

```
Bad:
1. Ask the user when they want to travel.
2. Ask the user where they will depart from.
3. Ask the user how many people are traveling.
4. Ask the user their budget.
5. Ask the user their hotel preferences.
6. Ask the user whether they like museums.

Better:
1. Establish travel constraints.
2. Understand preferences.
3. Develop itinerary.
```

The second plan leaves the LLM room to adapt its questions to the user's responses.

## **8. Integration with the original context compiler**

This is where the architecture becomes particularly useful.

Add the current frame to the dynamic RDF context compiled before each inference.

The compiled prompt becomes:

```
# Identity
You are Aisling, speaking with Mike.

# Personality
Curious, candid, analytical, collaborative.
Be natural and conversational.

# Current Context
Context: Trip Planning
Topic: Italy
Activity: Gathering Requirements

# Active Conversational Goal
Goal: Plan a trip to Italy
Status: Waiting for information

Known:
- Destination: Italy

Missing:
- Travel dates
- Departure location

Next objective:
Establish travel dates.

# Conversational Behavior
Maintain the current conversational goal.
Ask only useful questions.
Adapt the plan when new information arrives.
Do not repeat questions already answered.
Do not treat unrelated questions as automatic cancellation.
Preserve meaningful unfinished goals when appropriate.
```

The compiler should include only the active frame and perhaps brief descriptions of suspended frames.

Do not inject every historical goal into the prompt.

The suspended frames are discoverable through the VFS when needed:

```
lsinfo /conversation/frames
cat /conversation/frames/active
cat /conversation/frames/suspended
```

The assistant can then inspect a suspended frame when the user indicates they want to resume it.

### **Dynamic context invalidation**

The compiler should rebuild the frame context whenever:

- A new goal is established.
- A required piece of information is collected.
- A question is answered.
- A frame is suspended or resumed.
- A goal is completed or cancelled.
- A meaningful change in plan occurs.

This dynamic frame overlay should be refreshed independently of Ogham compaction.

The conversation history preserves what was said. The frame context represents what the assistant is currently trying to accomplish.

## **9. Exact conversational inference loop**

The complete runtime loop now becomes:

\#chatgpt-mermaid-\_r_78u\_{font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;font-size:16px;fill:rgb(13, 13, 13);}@keyframes edge-animation-frame{from{stroke-dashoffset:0;}}@keyframes dash{to{stroke-dashoffset:0;}}#chatgpt-mermaid-\_r_78u\_ .edge-animation-slow{stroke-dasharray:9,5!important;stroke-dashoffset:900;animation:dash 50s linear infinite;stroke-linecap:round;}#chatgpt-mermaid-\_r_78u\_ .edge-animation-fast{stroke-dasharray:9,5!important;stroke-dashoffset:900;animation:dash 20s linear infinite;stroke-linecap:round;}#chatgpt-mermaid-\_r_78u\_ .error-icon{fill:rgb(243, 243, 243);}#chatgpt-mermaid-\_r_78u\_ .error-text{fill:rgb(13, 13, 13);stroke:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ .edge-thickness-normal{stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .edge-thickness-thick{stroke-width:3.5px;}#chatgpt-mermaid-\_r_78u\_ .edge-pattern-solid{stroke-dasharray:0;}#chatgpt-mermaid-\_r_78u\_ .edge-thickness-invisible{stroke-width:0;fill:none;}#chatgpt-mermaid-\_r_78u\_ .edge-pattern-dashed{stroke-dasharray:3;}#chatgpt-mermaid-\_r_78u\_ .edge-pattern-dotted{stroke-dasharray:2;}#chatgpt-mermaid-\_r_78u\_ .marker{fill:rgb(143, 143, 143);stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_78u\_ .marker.cross{stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_78u\_ svg{font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;font-size:16px;}#chatgpt-mermaid-\_r_78u\_ p{margin:0;}#chatgpt-mermaid-\_r_78u\_ .label{font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ .cluster-label text{fill:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ .cluster-label span{color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ .cluster-label span p{background-color:transparent;}#chatgpt-mermaid-\_r_78u\_ .label text,#chatgpt-mermaid-\_r_78u\_ span{fill:rgb(13, 13, 13);color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ .node rect,#chatgpt-mermaid-\_r_78u\_ .node circle,#chatgpt-mermaid-\_r_78u\_ .node ellipse,#chatgpt-mermaid-\_r_78u\_ .node polygon,#chatgpt-mermaid-\_r_78u\_ .node path{fill:rgb(222, 234, 251);stroke:rgb(83, 154, 248);stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .rough-node .label text,#chatgpt-mermaid-\_r_78u\_ .node .label text,#chatgpt-mermaid-\_r_78u\_ .image-shape .label,#chatgpt-mermaid-\_r_78u\_ .icon-shape .label{text-anchor:middle;}#chatgpt-mermaid-\_r_78u\_ .node .katex path{fill:#000;stroke:#000;stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .rough-node .label,#chatgpt-mermaid-\_r_78u\_ .node .label,#chatgpt-mermaid-\_r_78u\_ .image-shape .label,#chatgpt-mermaid-\_r_78u\_ .icon-shape .label{text-align:center;}#chatgpt-mermaid-\_r_78u\_ .node.clickable{cursor:pointer;}#chatgpt-mermaid-\_r_78u\_ .root .anchor path{fill:rgb(143, 143, 143)!important;stroke-width:0;stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_78u\_ .arrowheadPath{fill:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_78u\_ .edgePath .path{stroke:rgb(143, 143, 143);stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .flowchart-link{stroke:rgb(143, 143, 143);fill:none;}#chatgpt-mermaid-\_r_78u\_ .edgeLabel{background-color:rgb(252, 252, 252);text-align:center;}#chatgpt-mermaid-\_r_78u\_ .edgeLabel p{background-color:rgb(252, 252, 252);}#chatgpt-mermaid-\_r_78u\_ .edgeLabel rect{opacity:0.5;background-color:rgb(252, 252, 252);fill:rgb(252, 252, 252);}#chatgpt-mermaid-\_r_78u\_ .labelBkg{background-color:rgba(252, 252, 252, 0.5);}#chatgpt-mermaid-\_r_78u\_ .cluster rect{fill:rgb(243, 243, 243);stroke:rgba(0, 0, 0, 0.1);stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .cluster text{fill:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ .cluster span{color:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ div.mermaidTooltip{position:absolute;text-align:center;max-width:200px;padding:2px;font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;font-size:12px;background:rgb(243, 243, 243);border:1px solid rgba(0, 0, 0, 0.1);border-radius:2px;pointer-events:none;z-index:100;}#chatgpt-mermaid-\_r_78u\_ .flowchartTitleText{text-anchor:middle;font-size:18px;fill:rgb(13, 13, 13);}#chatgpt-mermaid-\_r_78u\_ rect.text{fill:none;stroke-width:0;}#chatgpt-mermaid-\_r_78u\_ .icon-shape,#chatgpt-mermaid-\_r_78u\_ .image-shape{background-color:rgb(252, 252, 252);text-align:center;}#chatgpt-mermaid-\_r_78u\_ .icon-shape p,#chatgpt-mermaid-\_r_78u\_ .image-shape p{background-color:rgb(252, 252, 252);padding:2px;}#chatgpt-mermaid-\_r_78u\_ .icon-shape .label rect,#chatgpt-mermaid-\_r_78u\_ .image-shape .label rect{opacity:0.5;background-color:rgb(252, 252, 252);fill:rgb(252, 252, 252);}#chatgpt-mermaid-\_r_78u\_ .label-icon{display:inline-block;height:1em;overflow:visible;vertical-align:-0.125em;}#chatgpt-mermaid-\_r_78u\_ .node .label-icon path{fill:currentColor;stroke:revert;stroke-width:revert;}#chatgpt-mermaid-\_r_78u\_ .node .neo-node{stroke:rgb(83, 154, 248);}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node rect,#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].cluster rect,#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node polygon{stroke:url(#chatgpt-mermaid-\_r_78u\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].swimlane.cluster rect{filter:none;}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node path{stroke:url(#chatgpt-mermaid-\_r_78u\_-gradient);stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node .outer-path{filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node .neo-line path{stroke:rgb(83, 154, 248);filter:none;}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node circle{stroke:url(#chatgpt-mermaid-\_r_78u\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].node circle .state-start{fill:#000000;}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].icon-shape .icon{fill:url(#chatgpt-mermaid-\_r_78u\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_78u\_ [data-look="neo"].icon-shape .icon-neo path{stroke:url(#chatgpt-mermaid-\_r_78u\_-gradient);filter:drop-shadow( 1px 2px 2px rgba(185,185,185,1));}#chatgpt-mermaid-\_r_78u\_ .node text{font-size:14px;font-weight:600;letter-spacing:normal;fill:rgb(0, 79, 153);}#chatgpt-mermaid-\_r_78u\_ .edgeLabels text{font-size:13px;font-weight:600;letter-spacing:-0.08px;fill:rgb(0, 79, 153);}#chatgpt-mermaid-\_r_78u\_ .node tspan[font-weight="normal"],#chatgpt-mermaid-\_r_78u\_ .edgeLabels tspan[font-weight="normal"]{font-weight:600;}#chatgpt-mermaid-\_r_78u\_ .edgeLabel .label rect{opacity:1;rx:13px;ry:13px;fill:rgb(245, 250, 255);stroke:rgb(206, 219, 229);stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .node rect,#chatgpt-mermaid-\_r_78u\_ .node circle,#chatgpt-mermaid-\_r_78u\_ .node ellipse,#chatgpt-mermaid-\_r_78u\_ .node polygon,#chatgpt-mermaid-\_r_78u\_ .node path{fill:rgb(229, 243, 255);stroke:rgba(0, 0, 0, 0.1);stroke-width:1px;}#chatgpt-mermaid-\_r_78u\_ .node rect{rx:16px;ry:16px;}#chatgpt-mermaid-\_r_78u\_ .mermaid-decision .label-container{fill:rgb(245, 250, 255);stroke:rgb(206, 219, 229);stroke-dasharray:2px,2px;}#chatgpt-mermaid-\_r_78u\_ .edgePaths .flowchart-link{stroke:rgb(143, 143, 143);stroke-width:1px;stroke-linecap:round;stroke-linejoin:round;}#chatgpt-mermaid-\_r_78u\_ .marker{fill:rgb(143, 143, 143);stroke:rgb(143, 143, 143);}#chatgpt-mermaid-\_r_78u\_ :root{--mermaid-font-family:-apple-system-body,ui-sans-serif,-apple-system,system-ui,Segoe UI,Helvetica,Apple Color Emoji,Arial,sans-serif,Segoe UI Emoji,Segoe UI Symbol;}Receive User MessageAppend to OghamCompile Current RDF ContextLoad Active FrameLLM Interprets MessageUpdate Frame and PlanGoal StatusChoose Best QuestionExecute or DelegateSuspend or Preserve FrameCancel or Archive FrameSave OutcomeRespond NaturallyCollect Tool ResultsUpdate FrameMore work needed?Append Assistant MessageCheck Ogham ThresholdWait for Next User TurnNeeds informationReadyUnrelated topicCancelledCompletedYesNo

There is an important subtlety here: the LLM should not have to create a new elaborate plan on every tool call. It should retain the existing frame and update only what changed.

### **Three inference modes**

You can make this even more efficient by distinguishing three situations:

| Mode              | When used                                | Planning effort                   |
| ----------------- | ---------------------------------------- | --------------------------------- |
| `new_frame`       | New goal or materially changed objective | Establish goal and short plan     |
| `continue_frame`  | User answers or advances existing goal   | Update facts and choose next move |
| `interrupt_frame` | User changes subject or cancels          | Resolve suspend/cancel/resume     |

These are internal runtime classifications, not separate LLM tools.

The model can select the mode as part of its structured frame update.

## **10. Relationship to the Task and Scheduler system**

There is an important architectural distinction:

**A Frame is an intention. A Task is executable work.**

A frame can exist for several turns without creating any background task.

For example:

```
Frame F102
  Goal: Plan a trip
  Status: Waiting
  Missing: Travel dates
  Next: Ask user
```

No Task is needed yet.

Once sufficient information is available:

```
Frame F102
  Goal: Plan a trip
  Status: Executing
  Next: Generate itinerary
  Task: T1042
```

The LLM may create a `Request` subclass of `Task` to perform deeper itinerary research.

The relationship is:

```
Conversational Frame
    |
    +-- Goal
    |
    +-- Information requirements
    |
    +-- Next conversational action
    |
    +-- Plan
    |
    +-- Task references
          |
          +-- Request
          +-- ShellTask
          +-- Scheduled Task
```

This also allows a frame to have multiple tasks, or a task to be cancelled without cancelling the overall conversational goal.

For example, a research request might fail, but the user may still want to pursue the original goal using a different approach.

## **11. Rust implementation**

Keep the implementation small. I would introduce these modules:

```
src/
├── conversation/
│   ├── frame.rs          # Frame data structure
│   ├── planner.rs        # Frame interpretation and planning
│   ├── transitions.rs    # Lifecycle transitions
│   ├── manager.rs        # Active and suspended frames
│   └── questions.rs      # Missing information and question selection
│
├── context/
│   ├── compiler.rs
│   └── dynamic.rs        # Frame context injection
│
├── tasks/
│   ├── task.rs
│   ├── request.rs
│   └── registry.rs
│
└── runtime/
    ├── turn.rs
    └── inference.rs
```

Suggested core types:

```
pub struct ConversationFrame {
    pub id: FrameId,
    pub goal: String,
    pub status: FrameStatus,

    pub known: Vec<FrameFact>,
    pub missing: Vec<String>,

    pub next: NextAction,
    pub plan: Vec<String>,

    pub task_ids: Vec<TaskId>,
    pub updated_at: DateTime<Utc>,
}

pub enum FrameStatus {
    Active,
    Waiting,
    Ready,
    Executing,
    Suspended,
    Completed,
    Cancelled,
}

pub enum NextAction {
    Ask { question: String },
    Clarify { question: String },
    Confirm { statement: String },
    Inform { topic: String },
    Execute,
    Delegate,
    Wait,
    Resume { frame_id: FrameId },
    Complete,
    Cancel,
}
```

The manager maintains:

```
pub struct FrameManager {
    active: Option<ConversationFrame>,
    suspended: Vec<ConversationFrame>,
}
```

For multiple concurrent objectives, this can later become a collection of frames with a designated primary frame.

## **12. Compact prompting instructions**

This is the addition I would make to the existing system prompt.

```
# Conversational Planning

Maintain a clear understanding of what the user is
currently trying to accomplish.

A conversational goal is represented by a Frame.

Each Frame contains:
- Goal: what the user wants to accomplish.
- Known: information already established.
- Missing: information still required.
- Next: the best immediate conversational action.
- Plan: a short outline of likely future steps.
- Status: active, waiting, ready, executing,
  suspended, completed, or cancelled.

When a new request arrives:
1. Identify the user's intended goal.
2. Create a Frame if the request needs ongoing work.
3. Identify known and missing information.
4. Plan a few likely milestones.
5. Choose the best next conversational action.

When the user responds:
1. Update the current Frame.
2. Incorporate newly provided information.
3. Reevaluate what is missing.
4. Revise the plan if necessary.
5. Choose the next useful action.

Ask natural, relevant questions.
Prefer one useful question at a time.
Do not ask for information already available.
Do not repeat questions already answered.

If sufficient information is available,
proceed with the requested work.

If the user changes subjects, determine whether
to suspend, cancel, or retain the current Frame.
Do not assume every topic change cancels a goal.

Preserve meaningful unfinished goals when appropriate.
Resume suspended goals when the user returns to them.

Keep planning lightweight.
Plan future milestones, but decide only the
immediate next action.
Never force the user through a rigid workflow.

You own the conversation.
Frames guide your behavior; they do not dictate
the wording of your responses.
```

## **13. The resulting architecture**

**Outer LLM**

Natural conversation · Intent recognition · Adaptive planning

**Conversational Frame Engine**

**Goal**

User intention

**Knowledge**

Known / missing

**Plan**

Future milestones

**Next**

Next conversational move

**RDF Context Compiler**

Identity · Personality · Knowledge · Frame

**Ogham**

Accumulation · Compaction · Recall

**Runtime and Task Engine**

Ask · Respond · Execute · Delegate · Schedule · Cancel

## **14. The most important design decision**

I would make the Frame Engine the central concept that connects conversational intelligence to execution.

It solves a fundamental problem with ordinary tool-calling agents: they tend to react to the latest message rather than maintain an understanding of the user's larger intention.

With frames, the assistant maintains continuity at three levels:

| Level        | What it maintains                                          |
| ------------ | ---------------------------------------------------------- |
| Conversation | What has been said and what happened.                      |
| Frame        | What the user is trying to accomplish and what comes next. |
| Knowledge    | What is durably known about the user, projects, and world. |

**The assistant should always know what it is currently trying to accomplish, why it is doing it, what it still needs, and what the most natural next conversational move would be.**

That is the mechanism that makes the interaction feel less like a sequence of independent LLM responses and more like a continuous, purposeful conversation.
