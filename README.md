# KYNEX

Robot and factory simulation. KYNEX reads its scenes live from Kreate.

## Kreate link

KYNEX joins Kreate's shared session as a participant. It receives every edit
as soon as the relay forwards it: objects, transforms, meshes, and robot
links, joints, limits, inertia and rigid-body settings. The link is
read-only: KYNEX sends no patches, so it cannot change the scene in Kreate.

```
Kreate ──patch──▶ relay (kreate-collab, TCP 7878) ──patch──▶ KYNEX (KreateLink → Model)
```

1. In Kreate, open **File ▸ 공동 편집 세션… ▸ 이 장면으로 세션 열기** (set a key if you want one).
2. Run KYNEX:

   ```
   cargo run -p kynex -- link 127.0.0.1:7878 --key <session key>
   cargo run -p kynex -- link 192.168.0.12 --json      # one JSON object per line
   cargo run -p kynex -- inspect model.kreate          # a saved file, offline
   ```

If KYNEX starts before Kreate opens the session, it waits and connects once
the scene is there. It never seeds the session with an empty scene.

## Language

The viewer is in English unless Korean is chosen with the button by the
version (English / 한국어), kept in the browser. The page is written in
Korean; `crates/kynex-view/web/i18n.js` gives each phrase in English from
the tables in `web/i18n/` — one per part of the page, each looked in
first by its own part, as one Korean word may be two English ones — and
what KYNEX itself says (its messages, its equipment's names) from
`en-server.js`, with patterns for those with names and numbers in them.
Equipment placed while the page is in English is named in English.

## Version and releases

Each build is numbered: `major.minor.<build>`. The major.minor is the
workspace's (`version` in the root `Cargo.toml`). The build is the number of
commits since the one that last set that version, so the commit that sets
it is `x.y.0` and each commit after it goes up by one; it is the same on
every machine (`tools/version.rs`; `KYNEX_BUILD` in the environment gives
the number instead). To release a new version, set it in `Cargo.toml` in a
commit of its own and squash-merge that to `main`. A build from
a tree with changes not committed says `-dev` after it. `kynex --version`
prints it, and the viewer shows it by its name.

Every push to `main` that passes CI (`.github/workflows/ci.yml`: format,
clippy, the tests, and the demos' figures below) releases that build
(`.github/workflows/release.yml`) as `v<version>`: for Windows the
installer, the MSI and a zip of the programs (`tools/package.ps1`), for
Linux x64 and macOS arm64 a tar.gz. A push CI fails is not released.

**The demos' figures.** CI also runs each demo's first scenario for an
hour and holds it to what it made, and how busy its machines were, when
last measured (`KPIS` in `apps/kynex/src/demos.rs`): one that makes less
than 85% of that, or stops with an alarm, fails CI. Run it with
`cargo test -p kynex --lib demo_kpis -- --ignored` (a few seconds); a
change meant to move the figures puts what it prints in place of the
table.

**Updates** (`apps/kynex/src/update.rs`). KYNEX asks GitHub for the latest
release a little after it starts and every six hours after that. When the
release is newer, KYNEX downloads the file for this computer in the
background and checks it against the SHA-256 GitHub gives for it. It is
installed the next time KYNEX starts. To install it straight away, click
the green badge by the version (**지금 업데이트하고 다시 시작**): KYNEX
installs it and starts again with the same project, and the page reloads
once the new KYNEX answers. How an update is installed depends on how KYNEX
was installed:

| Installed with | Updated by |
|---|---|
| `setup.exe` (`unins000.exe` beside the program) | the new setup, run silently over it |
| the zip or a tar.gz, in a folder KYNEX can write to | the programs replaced where they are |
| the MSI, or a folder KYNEX cannot write to | nothing: the badge says a new version exists and links its release page |
| `cargo` (`-dev`, or run from `target`) | nothing: no check either |

Downloads go through the system's `curl` (PowerShell on a Windows without
it), so they use the system's proxy and certificates. Automatic updates
(download ahead, install at the next start) are on unless they are turned
off in the same menu, which is kept in `%APPDATA%\kynex\update.json`. An
update that does not take is not retried at every start. To turn checking
off entirely, set `KYNEX_NO_UPDATE=1`. `kynex update` installs the latest
release from the command line; `kynex update --check` only reports it.

## 3D viewer

```
kynex                                    # on its own, in the browser: the last project
cargo run -p kynex -- view --open        # the same, from the source
cargo run -p kynex -- view --project 셀.json
cargo run -p kynex -- view 127.0.0.1:7878 --key <session key> --open   # with a Kreate session
cargo run -p kynex -- view --kreate      # Kreate's session on this machine
```

KYNEX runs on its own: no Kreate is needed for anything but showing a
Kreate scene. Started with nothing (`kynex`, as an installed program is
started), it serves the viewer and opens it in the browser, with the
project last opened; the first time, a new one, `Documents\KYNEX\새
프로젝트.json`. Its own settings and the list of recent projects are kept in
`%APPDATA%\kynex`; nothing is written beside the program. A project open in
one KYNEX is not opened by another (a `<project>.lock` held beside it while
open, on Windows). A Kreate session is joined only when its address, or
`--kreate`, is given.

**Importing models.** **모델 가져오기** in the library (or a file dropped on
the scene) reads a CAD or mesh file with Kreate's readers, without Kreate:
STEP, STL, OBJ, FBX, glTF/GLB, 3MF and PLY. The model is kept as
equipment of the user's own, standing on the floor at its middle, placed
at the origin and selected; one edit to undo. With **원래 위치** ticked,
it is placed where it stood in the file instead. Use this for a whole
layout exported from Visual Components (or any other tool) as FBX or
STEP, so it comes in as it was laid out (see `docs/vc-layout-import.md`). STEP, glTF and 3MF name their units; for STL,
OBJ and PLY the unit is chosen (자동: mm for STL, m for the others). A model
over 2 million triangles, or over a kilometre, is refused. **Robots** come the
same way, as a robot description: a `.zip` of its folder (the `.urdf`
nearest the top, and the meshes it names — by `package://` or by a path
beside it — STL, OBJ, COLLADA or glTF), or a lone `.urdf` drawn with
shapes. It is read as the library's robots are, by Kreate's URDF reader,
and must have a joint that moves; a `.xacro` alone is refused (make the
URDF first). The robot goes under **내 로봇**, is placed at the origin
and selected, and is programmed, jogged and exported as any robot; its
grip points `grip_a` and `grip_b`, if it has them, are grippers. The zip
is kept in the project as it came (so the project opens anywhere) and is
unpacked once, by its hash, into `%APPDATA%\kynex
obots`, at most
5000 files and 512 MB, nothing written outside that folder whatever a
name in it says. It is read on a
thread of its own, so the viewer goes on meanwhile. Files go to `POST
/import` as bytes, from this computer or a device the viewer is shared with, at most 256 MB.

This opens `http://127.0.0.1:8090` in a browser. The viewer is a web page
that KYNEX serves itself. It works on Windows, macOS, Linux and tablets, in
any browser with WebGL, and there is nothing to install. The page and
three.js are built into the `kynex` binary, so the viewer also works on a
network with no internet.

- When a viewer connects, the stream (`/events`, Server-Sent Events) tells
  it a scene exists. The page then fetches `/scene.bin`: a JSON header
  followed by f32 matrices and vertices and u32 indices, read straight into
  typed arrays. After that, only changes travel, as JSON on the stream:
  matrices of moved objects, and meshes only when their geometry changes.
  Each change is derived only from the objects the session patch names,
  plus everything below them.
- Drawing: every part lives in one `THREE.BatchedMesh`, with three levels
  of detail per mesh (full, 25%, 6%, made with meshoptimizer). Each part is
  drawn at the level its size on screen calls for. The scene is rendered
  once into a target; edges come from that pass's depth in the composite.
  The shadow map is redrawn only when the scene changes.
- The scene tree is virtualized: only the rows in view are in the page.
- Coordinates stay in f32 world space. At 500 m from the origin, f32 still
  resolves about 0.03 mm, which is enough for a factory. Camera-relative
  rendering is left until a site is kilometres across.
- Panels: scene tree with search, a joint panel per robot (value, limits,
  out-of-limit warning, and posing: see below), an inspector for the selected object, and a view
  toolbar (fit, ISO / top / front / side, joint gizmos, wireframe, grid).
  Keys: `F` fit, `0`/`7`/`1`/`3` views, `J` `W` `G` toggles, `Esc` deselect.
- **Tablets and phones.** **도구 ▸ 태블릿·모바일에서 열기** shares the viewer
  with the other devices on the network while KYNEX runs. KYNEX then also
  listens on its port plus 100 (8190) and shows an address and its QR code.
  Both carry an access code; a device without it gets a page saying it is
  not let in. The device's browser keeps the code, so afterwards the plain
  address works too. **새 접속 코드** turns away every device that had the old
  code. Whether the viewer is shared, and the code, are kept in
  `%APPDATA%\kynex\share.json`. Windows asks for firewall permission the
  first time. A shared device can watch, run and lay out the cell. PLC
  settings, opening and saving projects, sharing itself and updates stay on
  this computer (`view::reaches_plc`). Opening the page on a tablet does
  not stop a run in progress, as opening it here does. Touch works as the
  mouse does, with two additions: a long press opens what a right click
  opens, and on a touch screen up to 1400 px wide the side panels become
  drawers.
- `--lan` shares the viewer this way from the start, on the viewer's own
  port, and prints the address with its code. The default is this machine
  only. Anyone let in can also pose the robots; that pose stays in KYNEX and
  never reaches Kreate.
- The server only answers requests addressed to `localhost` or to an IP
  address. This blocks DNS rebinding, where a web page elsewhere points its
  own name at this machine to read the scene. On the LAN, open the viewer by
  IP (`http://192.168.0.12:8190/?key=…`), not by machine name.
- `--file model.kreate` shows a saved file instead of a session.
- On screens narrower than 960 px, the side panels become drawers.

### Posing robots

The robot panel can pose a robot in the viewer. KYNEX works out the pose
(`crates/kynex-kin`) and shows it. Nothing is sent to Kreate: the robot
is marked **로컬 자세** and keeps that pose while the session moves on.
**세션 자세로** lets go of it, and the robot takes the session's pose again.

- **Joints**: drag a joint's bar. The joint stays within its limits. The
  robot follows the bar on the screen at once — what is beyond the joint
  turned (or slid) where the bar is, without waiting for KYNEX to answer —
  and takes KYNEX's own pose as each answer comes and once it is let go.
- **Run and pause**: the run badge over the view is the one run control:
  its button runs the flow and every robot with a program, as Space
  does, pauses them (일시정지), and goes on from where they were paused;
  − and + beside it set the clock's speed (as the − and + keys do).
  Every deadline of the simulation is a time on its clock, and the clock
  stands still while paused and while nothing runs: a cycle, a part on
  its way or an AMR loading goes on from where it was, however long the
  pause — nor does a page left alone run time on when next asked. A page
  opened or reloaded pauses what was running, at 1×. The toolbar's **처음으로** (or Home) puts everything
  back as it was before the run: programs and the flow stopped, every product taken away, the
  robots posed as they stood when the run started, AMRs and people where they were placed, the
  clock at 1×.
- **Smooth motion**: while a program or the flow runs, KYNEX tells poses
  some twenty times a second, not evenly, each stamped with when it was
  made. The page keeps each moving part's last few poses on that clock and
  draws it as it was a moment ago (about two tellings back), between the
  poses either side of then — so robots and parts move every frame, at the
  speed they were made to, rather than stepping.
- **TCP pendant**: X/Y/Z and Rx/Ry/Rz jog buttons, in world or tool
  axes. Hold a button to repeat. Steps are 1 mm · 1°, 10 mm · 5° or
  50 mm · 15°. **이동할 때 자세 유지** keeps the tool's orientation while it
  moves. It starts on for arms with six or more joints. Arms with fewer
  cannot keep an orientation everywhere, so for them it starts off.
- **Handle**: **핸들** puts a move/rotate handle on the TCP in the scene.
  Dragging it sends the tool after the handle.
- **Edges**: **모서리** turns clicks in the scene into picking an edge of
  a part, from its mesh: where two faces meet at more than 30°, joined
  end to end until three or more meet. The edge is drawn; **프로그램에
  추가** puts a path along it into the program after the chosen step: a
  MoveJ to a point clear of its start (50 mm by default), MoveL along it
  at the speed given (50 mm/s by default, a deburring pace) through as
  few points as keep within 0.5 mm of it, and a MoveL out again. The tool
  points into the edge along the bisector of its two faces, its X along
  the way it goes; each point is solved from the one before, and how
  many it cannot reach is said. Pick the TCP the work is done with (the
  tool's tip) first: the path is for it. Its moves after the first are
  the tool's work: within 0.2 m of where its tip goes on them, coming
  close to the part is not warned of, as at a gripper's grip.
- **Measure, report, video** (the toolbar): the ruler (M) measures between
  two points clicked on shapes — the distance and ΔX/ΔY/ΔZ in mm; the
  report opens a page to print or keep as a PDF: the cell from above and
  at an angle, every piece of equipment where it stands and its size,
  the robots and their programs, every role and its settings; ● records
  the 3D view as a WebM video until pressed again.
- **Snapping**: a robot let go within 0.25 m of a pedestal's or an AMR's
  top stands on it; a conveyor let go near another's end runs on from it,
  in line, flowing the same way, its belt as high. Placing and letting go
  of the move handle snap; hold Alt to let go where it is. Otherwise
  equipment placed or let go in the air, or below the grid, is set down:
  on the floor, or on what bears at least half of it (a pedestal, a
  table) — not on a conveyor running through it. Lamps, cranes and rails
  overhead stay where they are; a height typed in is kept.
- **What a setting is**: every setting in the inspector — position, the
  equipment's sizes, a role's values, the PLC and real-machine fields —,
  in the site's drawing and in the flow's settings has a **?** beside its
  name: pressed, it opens a short card saying what the value is, what it
  changes and a value to start from (Esc or a click elsewhere closes it).
- **Choosing in 3D**: a click on any part chooses the whole piece of
  equipment it belongs to; Alt+click chooses the part itself (the tree
  still lists every part).
- **My equipment**: **내 장비로 저장** in the inspector keeps the selected
  object and everything below it — shapes, colours, roles and their
  settings — in the library under 내 장비, saved with the project, to be
  placed again like any template (✕ takes it out, once none is placed).
  An object with a robot in it cannot be saved so.
- **Moving parts and connection points** (roles, so they are saved with
  the project and with 내 장비): a part below a CNC machine or moulding
  machine given the role **문** moves as that machine's door does —
  **미닫이** slides along its own X, Y or Z by **거리** (0: aside by its
  own width along the machine's X, as a part named `door` does), and
  **여닫이** swings by **각도** about that axis through a hinge picked on
  the shape with **회전 중심 찍기**. A machine may have several. A part
  given the role **연결점** at a picked point makes it a connection point
  of the equipment saved from it: a robot's stand, a conveyor's start or
  end, or the foot it stands on another's mount by. Both show as green
  dots.
- **Reach**: **범위** draws where the flange reaches within the joints'
  limits, see-through, swept round the first joint, with its section
  outlined; it follows the robot when moved. As a datasheet's working
  range, the arm running into itself or the floor is not counted.
- The TCP is the tool link plus a Z offset. The tool link is the link
  named `tcp`, `tool0`, `tool`, `flange`, `ee_link` or `end_effector`. If no
  link has one of those names, it is the link furthest out along the
  moving joints.
- When a pose cannot be reached, the arm goes as near as it can. The
  panel then shows how far off it is, in mm and degrees.

The inverse kinematics is damped least squares on the Jacobian, with the
joint limits enforced. It takes any tree Kreate holds: prismatic axes,
robots on tracks, and mimic joints. A drag solves from the current pose,
so the arm does not jump to another configuration. A request can ask for
random restarts (`"restarts": n`) when the start is far from the goal.

### Programs

Each robot card has a **프로그램**: a list of steps.

1. Pose the robot with the controls above.
2. Add the pose with **+ MoveJ** or **+ MoveL**. **+ MoveC** (a circular
   move) is pressed twice: at the pose its arc passes through, then at
   its end. The tool goes along the arc of the circle through where it
   starts, the via point and the end. A picked circular point shows its
   via point, to go to (→) or re-teach (⟳).
3. Between moves, add an action from **+ 동작**:
   - 그리퍼 잡기 / 놓기 (grip, release).
   - 장비 명령: open or close a CNC machine's door, clamp or unclamp its
     chuck, or start its cycle.
   - 신호 대기: wait until a machine says its door is open or closed, its
     chuck is clamped, it is idle, or its cycle is done.
   - 시간 대기: wait a set number of seconds.
   - 팔레트 다음 칸: move a pallet's count on to its next place (see
     below).

   An action's machine, grip point, command or signal is changed in its
   row. Clicking a step's row picks it, and the next step added goes
   after it.
4. **▶ 실행** runs the program (`apps/kynex/src/run.rs`). Each robot runs
   its own: started on another robot, a program goes on beside those
   running, on the same clock, and the timeline has a lane for each.

KYNEX times the moves (`kynex_kin::path`):

- **MoveJ**: all joints move at once and arrive together. The speed is a
  share of each joint's top speed (its URDF `velocity`).
- **MoveL**: the tool point moves along a straight line at the given
  mm/s, and its orientation turns evenly on the way. An arm with fewer
  than six joints holds the line only: its tool's orientation follows
  the joints.
- Each move speeds up, cruises and slows down. The list shows each move's
  time and the cycle time. **순환 재생** adds a move back to the first
  point and repeats the cycle.
- A move that cannot run as asked is planned as near as it can be, then
  flagged in the list. This happens when a line leaves the reachable
  space, when a line needs a joint to go faster than it can (the move is
  slowed and the factor is shown), when a line ends in a different
  arm configuration than the one taught, or when a line or an arc passes
  near a singularity: where, and which joints would race there (the
  Jacobian's least singular value under 10 mm/rad, a turn of the tool
  counted as 0.1 m — about 10° from a wrist singularity, 5° from an
  elbow's). The robot panel says so for the pose the robot is in, too.
- The tool's path is drawn in the scene in blue, and the points in white.
- Each point has buttons to go to it (→), re-teach it from the current
  pose (⟳) or delete it (✕). They show while the row is pointed at. Its
  J/L chip switches it between MoveJ and MoveL.
- **⌖** sets a point in the frame of the equipment nearest it: a CNC
  machine or a pallet. The line under the point shows its frame, to be
  changed there (월드 for none).
  - In a machine's frame, the point moves with the machine: move or turn
    the machine in the library and the program still reaches its chuck.
  - On a pallet, a point also goes from place to place. Teach the moves
    over one place of the pallet: above it, down to it, back up. A run
    takes each such point to the place the pallet's count has reached,
    at the same height and turn. **팔레트 다음 칸** moves the count on,
    from the last place back to the first. One program then goes through
    the whole pallet: the infeed place by place, the outfeed filling up.
  - The joints are solved from the taught ones, so the arm keeps the
    posture it was taught in.
  - The place a point was taught over is the one nearest the tool point
    or a grip point, so a double gripper's offset grip points count too.
  - A place the arm cannot reach stops the run with an alarm.
- **Blend**: a picked point shows its blend radius (**블렌드**, mm). A
  point with one is passed without stopping: the next move starts while
  the tool is still that close to it, and the tool rounds the corner
  within about the radius (`◠50` beside its name). Only into another
  move: before an action the robot stops, as it must to grip or wait.
  The moves' time and a run both count the time saved. URScript writes
  it as the move's `r=`, and a circular move as `movec`.
- **Programs and routines**: a robot has its main program (메인) and the
  routines it calls, picked beside **프로그램**: **+** makes a routine,
  **✎** renames the one shown, **✕** removes it (not the main one).
  **서브루틴 호출** in **+ 동작** runs another of the robot's programs a
  number of times and comes back. Renaming a routine renames its calls.
  - A run, and URScript, take the program with its calls replaced by what
    they call, so blends, pallet places and frames work across them; the
    run shows the routine and its own step (`쉬기 · 2단계`).
  - A routine calling itself, or calls deeper than eight, stop the run
    with an alarm saying so.
  - ▶ 실행 runs the program shown; a scenario comparison runs each
    robot's main program.
- **Branches, loops and variables**: under **+ 동작 → 흐름**, **만약**
  runs the steps up to its **끝** only if its condition holds (with an
  **아니면** for the other case), and **반복** runs them again and again
  while it holds. Each comes with its **끝**, and the next steps go
  inside it; the steps within are set in. A condition tests a machine's
  signal (문 열림, 가공 완료 …), a PLC signal, or a variable against a
  number (=, ≠, <, >, ≤, ≥). **변수 정하기** sets a variable, or adds to
  it with `+=`. Variables start at 0 and keep their values from cycle to
  cycle, as a controller keeps them.
  - A block left without its **끝**, or an **아니면** or **끝** without
    its **만약**, stops the run before it starts, saying which step.
  - Exported, the blocks go as the controller's own: `if`/`while` in
    URScript and DRL, `IF`/`WHILE` in RAPID, and labelled jumps in TP,
    with variables as `kv_<name>` (TP: `R[61]` on, sixteen at most).
    A machine's signal goes as the input it is wired to; a PLC signal,
    or a machine signal not wired, is refused, since a test the
    controller cannot make would change what it does. The first move
    must lie outside every block: the controller starts there.
- **Order**: a picked step, or a span picked with Shift-click, moves up
  or down past its neighbour with ↑ and ↓ under the add buttons. Tending
  two machines in turn is laid out this way: load one, load the other,
  then unload each as it is done.
- **The same work at another machine**: click a step, then Shift-click
  another to pick the steps between. **CNC 골라 복제…** copies them after
  the span for another machine. Commands and waits for the first machine
  become the other's. The points in the first machine's frame are solved
  again to stand as far from the other. Other points, such as those on a
  pallet, are copied as they are. Set the points' frames before copying.
- The time shown beside the program (**이동**) is its moves'. With
  actions, a cycle also waits for machines, so the cycle time is measured
  by running it.

**Running**: steps run by the simulation's clock, and the CNC machines
run by the same clock.

- A move is planned when it starts, from wherever the robot is then.
- A wait holds until the machine says what it waits for.
- A step the cell refuses stops the run with an alarm that says why, as a
  controller would. For example: starting a cycle with the door open,
  gripping with nothing there, or opening the door while machining.
- **배속** runs the clock 1–20 times real time, so a 90 s cycle takes
  4.5 s at 20×.
- With **순환 재생** the program runs again from its first step. The
  panel shows the step running, how many cycles have run and how long
  the last one took.
- A run starts with the infeed stocked: every free place gets a raw part.
  While a program runs round, an operator is assumed to keep the cell
  supplied. A pallet the program goes through with 팔레트 다음 칸 is
  changed whole: the infeed once it is empty, the outfeed once it is
  full. A pallet the program always uses at one place is kept supplied
  place by place, as in a scenario comparison.
- Moving the robot by hand (jog, IK, → to a point, 세션 자세로) stops the
  run.
- The path check (Collisions, below) takes the program's door commands
  into account: a door the program has opened by a move is out of that
  move's way.

**타임라인** (toolbar) shows what the robot and each CNC machine did
while the program ran, as a Gantt chart (`apps/kynex/src/timeline.rs`):

- The robot's lane: moving, gripping, waiting for a machine's signal,
  waiting a set time, and the alarm that stopped the run.
- Each machine's lane: cutting, its door moving, a finished part waiting
  to be taken out, and idle.
- Beside each lane is its share of the run: a machine's utilization (the
  time it cut), the robot's working and waiting time.
- At the top: the time run, the parts finished and the parts an hour.
  Run with 순환 재생 for the rate of a steady cycle. With a process flow
  run, they are what came out of the flow.
- Spans too thin to see are drawn as one, of what filled most of it.
- A new run starts a new timeline. The panel keeps the last one.

**통계** (the panel's second tab) shows the last run's statistics
(`crates/kynex-view/web/stats.js`):

- Figures: the time run, the parts finished, the parts an hour, and the
  time between finished parts (mean, least, most).
- 장비별 상태: each robot's and machine's time as one bar, split by
  state (moving, waiting, cutting, idle and so on), each with its share.
- 누적 완성 수: the parts finished against time, a step for each. A
  dashed line shows the average pace.
- **CSV 내보내기** downloads a CSV file that a spreadsheet opens with its
  Korean intact. It holds the figures, each lane's seconds and share per
  state, when each part was finished, and every span of the timeline.
- **보고서 (PDF)** opens the charts and a table on one page, to print or
  save as a PDF.
- The scenario comparison has a **CSV** button too.
- With a process flow run, the figures are the flow's: parts out, an
  hour, in process (WIP: now, its mean over the run and its most) and
  lead time (mean, least, most). They are summed over the time as it goes
  by (`apps/kynex/src/cell/figures.rs`), not sampled, so mean WIP is parts
  an hour times lead time, as Little's law has it. Also:
  - **리드타임 분포**: a histogram, with the time half (P50), nine in ten
    (P90) and nineteen in twenty (P95) of the parts were through in. The
    few that took far longer than the rest are one bar at its end.
  - **부품 하나의 시간**: of a part's time in the flow, how much it was
    worked on, on its way, and waiting.
  - **대기 재공**: how many parts stood at each source, station, buffer
    and belt (mean, most), how many of them were done and only waiting for
    an AMR, a person, a robot or room ahead (**운반 대기**: many, and there
    is too little transport), and the share of the time it was full, when
    it holds back what feeds it.
  - **전력**: with **소비 전력** (at work) and **대기 전력** (on, not at
    work) in kW set on stations, machines, conveyors and AMRs: the energy
    drawn, all told and for each part, its cost, its CO₂, and what drew
    most. **전기** (won a kWh, 180 unless set) and **CO₂** (kg a kWh, 0.42
    unless set) are in the tab's bar. What the power costs counts in the
    cost of a part.
- **병목**: the robot, machine, station, AMR or operator at work the
  greatest share of the time. Work is moving, gripping, machining,
  driving, walking or working. The table **작업·막힘·대기** lists each
  one's share at work, blocked, waiting and idle, the bottleneck first.
  A station often blocked points to what comes after it. The CSV and the
  report carry the same.

**시나리오 비교** (the panel's third tab) answers questions such as "how
many parts an hour with one CNC machine, and with two?"
(`apps/kynex/src/scenario.rs`):

1. Lay out the cell and make its program. Save it with **현재 구성 저장**.
   A scenario holds the equipment, the cell's roles and the programs, in
   the project file.
2. Change something, such as a second machine, a machining cycle or a
   gripper, and save again under another name. The same name saves over.
3. **▶ 모두 실행** runs every scenario for 1, 8 or 24 hours on the
   simulation's clock, away from the view. The table shows each one's
   parts finished, parts an hour (the best is marked), the utilization of
   its machines, stations, AMRs and operators, and the robots' share at
   work. For a process flow it also shows lead time. It names the
   bottleneck: what was at work the most. A program that stops on an
   alarm shows why. A scenario with a process flow runs the flow
   alongside the programs, or alone if it has none. `kynex compare`
   prints the same table. **CSV** downloads it. A bar shows how far it is,
   and **■ 중지** stops it.
4. **불러오기** puts a scenario's equipment, roles and programs back, to
   change it further.

While comparing:

- Every program runs round and round.
- An operator is assumed to keep the cell supplied: a raw part on every
  free place of the infeed, and finished parts taken off the outfeed as
  they are set down. These count as the parts delivered.
- The first cycle, before a part is done, is in the figures, so a longer
  run gives a rate closer to steady.

Runs of two scenarios with one seed have the same luck: every station's
times, breakdowns, repairs and scrap come from random numbers of its own
(`apps/kynex/src/cell/chance.rs`), so changing one leaves the others' as
they were. **첫 시나리오 대비** compares the runs one by one for that
reason: how many more or fewer an hour than the first scenario, with its
95 % interval, and **차이 불분명** where that could be chance.

**분석**, under the comparison, studies the cell as it stands by running it
many times (`apps/kynex/src/study.rs`), for the hours and repeats chosen
above:

- **워밍업 찾기**: how long the line takes to fill and run steadily, from
  its WIP and its rate over time (by MSER, the usual rule for it), with a
  button that sets it, and how long a run should be.
- **개선 효과 순위**: each setting that could be better — a station's
  cycle, breakdowns and repairs, queues, buffers, speeds — made 10 %
  better, one at a time, and ranked by the parts an hour it brings. It
  says what is worth spending on, and what is not.
- **최적 조합 찾기**: several settings together, each over a range, for
  the most parts an hour, the least cost for each or the shortest lead
  time, with a least rate to keep if one is given. All combinations are
  run if there are no more than **최대 시도**; else some spread over all of
  them, then those round the best. Those no worse than the best beyond
  chance are marked. **적용** puts a combination into the cell.

The same comparison and studies run from the command line, without the
viewer:

```
cargo run -p kynex -- compare --project kynex-project.json --hours 8
cargo run -p kynex -- compare --file cell.kreate --json   # the session's scene from a file
cargo run -p kynex -- compare --project line.json --precision 2   # until sure to within 2 %
cargo run -p kynex -- study warmup --project line.json --hours 8
cargo run -p kynex -- study sensitivity --project line.json
cargo run -p kynex -- study optimize --project line.json --vary "공정 스테이션 1:cycle=10..30/5"
```

Programs, and the cell's roles (below), are saved to the project file:
the one last opened, or one named with `--project FILE` (a
`kynex-project.json` left by an older KYNEX in the folder it is started in
is still opened, when no project has been opened yet). An older
`kynex-programs.json` is read once if no project file exists yet. Every change
is written straight away. A program records its robot, joints and tool by
identity and by name. When Kreate builds the scene again and numbers the
objects anew, the program finds them again by name.

**Undo.** Ctrl+Z undoes the last edit to the project and Ctrl+Y (or
Ctrl+Shift+Z) redoes it; so do the arrows beside the project button,
which say what they would undo or redo. Edits are equipment placed,
moved, sized, copied or removed, cell roles and their settings, program
steps and routines, and PLC wiring; a handle dragged or a number typed
is one edit, not one per frame or key. Up to 100 are kept, until another
project is opened. What runs stops on an undo; the robots stay as posed.
Like loading a scenario, only the computer KYNEX runs on can undo.

**Several at once.** Ctrl- or Shift-click on placed equipment, in the
scene or in the library's list, adds it to the selection or takes it out;
the inspector says how many are selected. The handle then moves all of
them, and turns them about the one it is on; Delete removes them all;
Ctrl+D copies them half a metre aside and selects the copies; Ctrl+C and
Ctrl+V copy and paste them, each paste a step further along. A copy
takes its original's size, turn and cell settings (cycle time, door,
grid), not its PLC wiring or the real machine it follows. Each of these
is one edit to undo. A new item takes the first number its kind's names
do not have, so no two names are alike.

**Placing exactly.** The inspector's **스냅** sets the handle's steps: a
grid of 10, 50, 100 or 500 mm to move on (a click that places equipment
lands on it too), shown while the handle moves; and, while it turns
(**회전**), **각도 스냅**: 5, 15 (unless chosen otherwise), 45 or 90°, each
angle a multiple of it from 0° — equipment at 7° turns to 0°, 15°, 30° —
not steps from where it stood. The choices are kept in the browser. **X축** and **Y축** tilt equipment, before its turn about
Z: a robot on a wall at 90°, one hung under a gantry at 180°, which
still reaches as it should. Tilted equipment does not snap onto
connection points. With several selected, **정렬** lines them up by
their boxes: to a side or the middle of the one selected, its floor
height, one against the next along X or Y, or evenly spaced between the
outermost two.

**More of one.** The inspector's name is equipment's name, to change:
programs find it by name, its cell role takes it, and no other item may
have it. 🔓 locks the equipment selected (🔒 in the list): it is not
moved, sized or removed until unlocked, and stays locked in the project.
◉ hides it on this page alone (◌ in the list), until shown again.
**배열·대칭 복사** copies the equipment selected along a line (count,
spacing in X and Y), round a centre (count; each copy turned with it), or
mirrored beside itself across the far side of its box in X or Y: places
and headings mirrored, its shape not. Each is one edit. The measuring
tool (M) takes a third point for the angle at the second.

**Program steps.** A step clicked, and another Shift-clicked, picks the
steps between. The bar under the add buttons then copies them (⧉,
Ctrl+C while the program was last clicked in) and pastes what was copied
after the step picked (⎘, Ctrl+V), into this robot's program or another
robot's of as many joints: by its joints' names, else in their order.
A robot of other joints refuses them. With several picked, **J**, **L**
and **R** set their MoveJ speed (%), MoveL and MoveC speed (mm/s) or
blend radius (mm) at once. Steps are dragged in the list to another
place, the span picked with them if the step dragged is in it. Each is
one edit to undo.

**Projects.** The folder button at the left of the toolbar shows the
project open; it opens the project panel. **새로 만들기** makes an empty
project under the name typed and opens it. **다른 이름으로 저장** saves
the project as it is under that name, and saves to it from then on. The
list below holds the projects in the projects folder, the last changed
first; one clicked is opened. That folder is `Documents/KYNEX` in the
user's home (`KYNEX_PROJECTS` sets another). A project is a file there,
`<name>.json`; names are only names, never paths. Before another
project opens, the one open is saved; its programs stop, its PLC link
and real machines followed are let go, and the viewers are shown the
new one whole. The scene's geometry still comes from Kreate, or from
`--file`; the project holds what KYNEX adds to it. As with the PLC, only
the computer KYNEX runs on can make, open or save projects.

Opening another project — or a new one, a demo, a sample — asks what to do
with this one: **저장하고 열기** keeps it as it stands; **저장하지 않고 열기**
puts it back as it was last saved — when it was opened, or when **저장**
was last pressed —, what changed since left out (a project that was never
saved is removed). The project file is still written whenever anything
changes, so nothing is lost to a crash. **새로 만들기** asks the new
project's name in the same dialog. The panels over the toolbar —
projects, the site's drawing, the PLC — close when something outside
them is clicked, or on Esc.

**AI 채팅.** The right panel's second tab is a chat with Claude, GPT, Gemini or EXAONE (LG AI Research) that works the
simulation. Pick the provider, the model (Claude Opus 5.5, GPT-5,
Gemini 2.5 Pro and K-EXAONE 2.5 `k-exaone_v2.5` to start with; any other can be typed in) and paste an API
key, then press 저장. The key is kept by KYNEX with the user's settings
(`ai.json` beside `recent.json`, for the user alone to read; never in a
project file), so it is there in whichever window or port the page opens;
the panel shows only its last four characters. The page calls the provider
itself (`web/chat.js`), falling back on this computer to the local-only
proxy (`POST /api/v1/ai/proxy`) when a provider or self-hosted server does
not send browser CORS headers. The model works through tools
that are the page's own requests to KYNEX:
- read the scene, the flow and its figures (`get_state`) and the library's templates;
- place, move, resize and remove equipment;
- set a flow component's role and props, link components;
- start, pause, resume, stop or reset the run, set its speed, and wait
  while it runs;
- save and compare scenarios, run the studies (warm-up, what is worth
  improving, the best settings), and fit measured times;
- send any other request (`kynex_request`).

What it changes can be undone as any change can. Each tool call shows in
the conversation, a failed one in red, and 중지 stops it between calls.
After a change it waits for KYNEX to tell the page of it before it reads
the state again. With Claude, a request its safeguards decline goes to a
fallback model (`fallbacks: "default"`), and the conversation so far is
read from the prompt cache on each round. With EXAONE (`api.exaone.ai`),
requests default to `reasoning_effort: "low"` for responsive tool loops and
retry briefly on `429` rate limits; setting a custom API URL lets you point
at a self-hosted EXAONE (e.g. K-EXAONE 2.0 on vLLM/Ollama) as well.

**MCP 서버 (`kynex mcp`).** External MCP clients (Claude Desktop, Cursor,
Claude Code, etc.) can drive a running KYNEX instance over stdio JSON-RPC 2.0
(`kynex mcp --url http://127.0.0.1:8090`) or Streamable HTTP
(`kynex mcp --http 127.0.0.1:8091 --url http://127.0.0.1:8090`). It exposes
7 live resources (`kynex://health`, `kynex://state/{cell,library,timeline,contacts,programs,scenarios}`)
and 18 tools (`kynex_health`, `get_state`, `list_templates`, `place_equipment`,
`move_equipment`, `set_equipment_params`, `remove_equipment`, `set_flow_role`,
`link_flow`, `set_rework_route`, `run_flow`, `set_speed`, `get_contacts`,
`get_timeline`, `compare_scenarios`, `run_study`, `fit_times`, `kynex_op`). Sensitive ops (PLC linking,
AI keys, LAN share, project switching) are blocked by default unless
`--allow-unsafe` is passed.

**예제 (demos).** Under the projects, the panel lists the demo projects
that come with KYNEX, built into it (`apps/kynex/demos`, `demos.rs`), so
every build and installer has them: 성능 데모 공장, 공장 내부 전시, 대규모
물류 창고, 자동차 공장, LCD 공장, 음료 공장, 정유 공장, 반도체 공장, 블럭 조립
공장 — each with its
process flow and its scenarios to compare. One clicked is copied into the projects
folder under its name and opened; what is changed is saved to the copy.
Opened again, a copy still as the demo came — run, perhaps, but nothing
changed in it — is opened again; one changed is left alone and another
copy made (`자동차 공장 2`, …), never over a project already there, so the
demo can always be had as it came. A test runs each
demo's first scenario, so a demo the program no longer reads is caught;
to change a demo, open its copy, change it, and copy the file over the
one in `apps/kynex/demos`.

**음료 공장** is a PET bottling line for 24,000 bottles an hour, its flow
counted in trays of 24: preforms blown to bottles, rinsed, filled and
capped, inspected, labelled, gathered on the accumulation table,
shrink-wrapped in packs, palletised sixty packs to a pallet, wrapped, and
taken by two AMRs to the warehouse; the syrup room's tanks beside it. The
line is balanced: where one machine would hold it back, two stand side
by side — two blow moulders, two fillers, two labellers —, the fillers
the slowest by a little (the line's heart) and the rest 10–15 % faster
after their breakdowns, so each machine is at work 75–90 % of the time.
No two pieces of equipment run into each other (a test checks it). Each
part is drawn as it is at its stage — a tray of preforms, of bottles, a
pack, a pallet. Six scenarios: fewer labeller breakdowns, a bigger
accumulation table, faster fillers, blow moulders breaking down more
often, and one filler alone, to see what the second is worth. It is built by `apps/kynex/src/demos/beverage.rs`
(`cargo test -p kynex --release -- --ignored make_beverage_plant`), its
equipment in the library's 음료 공장 group (`library/beverage.rs`).

**정유 공장** is a refinery of 120,000 barrels of crude a day, its flow
counted in lots of 1,000 barrels: crude unloaded at the jetty into three
tanks, desalted, and distilled in the crude unit into four cuts, one to
each unit after it — naphtha hydrotreated and reformed to petrol,
kerosene hydrotreated to jet fuel, gas oil hydrotreated to diesel, and
the residue distilled again under vacuum, its gas oil cracked in the FCC
to petrol and its residue sent to the heavy fuel oil tank. The crude unit
is the refinery's heart and sets its pace; every unit after it is sized
5–15 % above the cut it is given, after its breakdowns. A lot is drawn as
an ISO tank container in its oil's colour. Six scenarios: 10 % more
crude (and what then holds it back), the FCC breaking down more often, a
bigger reformer, both, and a tanker late. The library's 정유 공장 group
has its equipment (`library/refinery.rs`): floating-roof tanks,
distillation columns, fired heaters, reactors, horizontal vessels, the
FCC, air coolers, LPG spheres, the flare stack and the control room. It
is built by `apps/kynex/src/demos/refinery.rs`; both plants are checked
for equipment running into each other.

**블럭 조립 공장** puts blocks of three colours together. Yellow, red and
blue blocks come into the material store and wait on a slide rack of one
shelf. A robot on a pedestal in front of the rack picks them onto the
outfeed conveyor behind it.
Four AMRs, each with a jointed arm on it, take each block from the
conveyor's end to a mock-up machine of its colour: two of each colour,
one either side of the aisle, shared evenly. A machine keeps a block
about a minute, as if it worked on it, then an AMR takes it to the
assembly. There a yellow block on the left jig and a red or blue one on
the right are put together side by side, and drawn so. The vision
inspector checks the pair's colours, taking out one in fifty, and an AMR
puts the pair on the shelves of the finished-goods slide racks; from
there, when one has nothing more pressing, an AMR takes each out to
shipping (출하) by the shipping door — some 35 an hour. The AMRs
drive one way round the aisle and park on spurs off its two ends. The
blocks are drawn from a bag of two yellow, a red and a blue, shuffled, so
that neither side of the assembly gets far ahead and jams its jig. It is
built by `apps/kynex/src/demos/blocks.rs` and checked for clashes.

**기능별 샘플.** Below the demos, eleven small samples, each showing one
thing KYNEX does: a line on a site plan, a
CNC machine as a station, conveyors and racks, variation and repeated
runs, products, orders, an operator, AMRs, a robot carrying parts, a
robot program, sensors and axes (`apps/kynex/demos/samples`, `SAMPLES` in
`demos.rs`). They open as the demos do, as copies; a test runs each that
runs by itself.

**URScript** downloads the program as a `.script` file for a Universal
Robots controller, **RAPID** as a `.mod` module for an ABB one, **DRL**
as a `.drl` program for a Doosan Robotics one, and **TP** as an `.ls` file for a FANUC one. Only the button for the
robot's own controller shows, when its description tells whose it is. The program is first made into one any vendor's
controller can be given (`kynex_kin::post`: its moves, and between them
outputs set or pulsed, inputs waited for, pauses, a pallet's count moved
on), then written by the vendor's writer (`kynex_kin::urscript` for
Universal Robots, `kynex_kin::rapid` for ABB). The exports of three
programs, and of stage 1's cell as RAPID, are kept as they are
(`apps/kynex/src/run/golden`): a writer that writes them otherwise fails
the tests. The program must be for a robot
with six revolute joints. Actions go as script once the cell is wired to
the controller: under **I/O 연결** in the inspector of a gripper, a
machine or a conveyor, give each of its outputs and inputs a number (0–7
the standard digital I/O, 8–15 the configurable, 16–17 the tool's; for
ABB, signals `DO_KYNEX_n` and `DI_KYNEX_n`, listed at the top of the
module, to be set up on the controller). In RAPID, joint moves go as
`MoveAbsJ` with the taught joints, lines and arcs as `MoveL`/`MoveC` to
targets in the base frame (`wobj0`), blends as `zonedata`, pallet points
by `Offs`. Names and comments are kept to ASCII; other letters become
`?` or `_`.

- A grip sets the gripper's output (release clears it), then waits for
  its "closed" input, or its open/close time if it has none.
- A command to a machine pulses its output for 0.2 s.
- A wait holds until its input is on (`while (not get_…_digital_in(n)):
  sync()`).
- A pause is `sleep`. Points on a pallet go to the place the script
  counts to: the pallet's places are a list at the top, **팔레트 다음 칸**
  counts on, and the point's pose is moved by `pose_add`.
- An action not wired, and an AMR's drive, is written as a comment where
  it falls (`# KYNEX, not exported until its I/O is mapped: …`), to be
  completed on the controller.

- On URSim (free, in Docker) the program runs as exported, and its moves
  take what KYNEX plans to within a few percent (`tools/ursim`):

  ```
  docker run -d --rm --name kynex-ursim -e ROBOT_MODEL=UR10 \
      -p 30001-30004:30001-30004 -p 29999:29999 universalrobots/ursim_e-series
  cargo test -p kynex ursim_program -- --ignored
  python tools/ursim/check.py
  ```

  The e-Series image takes `UR10`, not `UR10E`; given a name it does not
  know, it runs a UR5e. `cargo test -p kynex ursim_wired_program --
  --ignored` and `check.py --io` run the program wired (its gripper on DO
  0, the machine's commands on DO 2–6) twice round: the tool ends every
  move where KYNEX says, the second time at the pallets' next places, and
  the gripper's output goes on and off. Before its first program the robot is powered on
  and its brakes released over the dashboard server.

  Each move's number goes on register 0 as it starts and on register 1
  once it is done, so a move is timed alone: a gripper's time or a pulse
  to a machine after it is not counted as moving.
- **Stage 1's cell** (two CNC machines, a double gripper; the test
  `stage_ones_cell_runs_half_an_hour_with_both_machines_busy`): the main
  program loads both machines, then calls the swap at each — the finished
  part out with grip_b, the raw part in with grip_a — over and over.
  Its paths touch nothing and come within 20 mm of nothing. Half an hour
  of it runs without an alarm: each machine cuts about 80 % of the time,
  60 parts an hour. On URSim (`cargo test -p kynex ursim_stage_one --
  --ignored`, then `check.py --name stage1` and `--io --name stage1`) its
  81 moves take 3.3 % longer than KYNEX plans, and every one ends where
  KYNEX says.
- **On Doosan's emulator** (free, in Docker; the same cell on an M1013,
  on a 1.2 m pedestal for its shorter reach to a tool held down):

  ```
  docker run -d --rm --privileged --name kynex_emulator -e ROBOT_MODEL=M1013       -p 12345:12345 doosanrobot/dsr_emulator:3.0.1
  docker build -t kynex-run-drl tools/doosan
  cargo test -p kynex doosan_stage_one -- --ignored
  python tools/doosan/check.py
  ```

  `tools/doosan/run_drl` (built with Doosan's DRFL) registers the TCP and
  starts the program; what it does is read from the emulator's log. Its
  81 moves take 7.3 % longer than KYNEX plans — the controller takes about
  0.1 s more over each move, short ones the most — and each ends within
  1 mm of where KYNEX says.
- DRL: joint moves are `movej` to the taught joints, each joint at its
  share of its own top speed; lines and arcs `movel`/`movec` to poses in
  `DR_BASE` (mm, ZYZ degrees); a joint move to a pallet place `movejx` in
  the taught posture (`get_solution_space`). DRL cannot make a TCP: the
  program names `KYNEX` with `set_tcp`, and gives its values at the top,
  to register on the teach pendant. I/O 0–15 are the controller's 1–16,
  16–17 the tool's 1–2.
- **TP** (FANUC, `kynex_kin::fanuc`) downloads an `.ls` file, the TP
  program's text form, for a controller with the ASCII program loader or
  to be made into a TP file with FANUC's tools. Positions are in joint
  form, exactly as taught, with J3 written from level as FANUC counts it
  (the description's joint 3 less joint 2, the J2/J3 interaction); `J` at
  a share of top speed, `L`/`C` in mm/sec; a blend is `CNT` with its
  radius in mm as the value (CNT is no distance on a FANUC, so the corner
  is only near it). The tool is user tool 1, set at the start from
  `PR[49]`; positions are in the world frame (user frame 0, the `base`
  link at J2's height). I/O 0–15 are `DO`/`DI[1–16]`, 16–17 the wrist's
  `RO`/`RI[1–2]`. Pallets: places in `PR[51]`–`PR[100]`, counts in
  `R[81]` on, `R[90]` and `PR[50]` scratch; a move on a pallet goes in
  Cartesian form with its `CONFIG` worked out from the taught joints, by
  `Offset,PR[50]`. Markers in `R[98]`/`R[99]`. A robot with a track is
  refused; a positioner's turn is a remark. No free simulator runs TP, so
  it is checked against a kept file (`crates/kynex-kin/src/fanuc/golden.ls`)
  and has not run on a controller.
- MoveJ becomes `movej` with the taught joint positions.
- MoveL becomes `movel` to the taught tool pose, in the controller's base
  frame (the `base` link, half a turn from `base_link`).
- The tool point is set with `set_tcp`, measured from `tool0`.
- The robot first goes to the first point with `movej`. With 순환 재생
  on, the rest runs in a `while (True):` loop.
- The controller times moves in its own way, so a cycle on the robot is
  close to the planned cycle, but not equal to it.

### Everything shown

The page shows every setting and role at once. It once had a 초급 / 중급 /
전문가 switch in the header that hid the factory's detail and the robots'
programs and wiring until asked for; it is gone, as sorting by it said
little, and so is what was left of it in the code. The timeline panel's
2D 공정 흐름도 went too: links are made in the 3D view alone.

### Linking, and the bottleneck in colour

Links are made in link mode (see *Linking by drag and drop* below). A
piece's inspector lists the links it has — **이전 공정** and **이후 공정**,
each with what carries along it; clicked, that piece is selected — not
every piece it could link to.

In link mode the equipment under the pointer has an orange handle (➔)
over it: dragged onto other equipment, it links the two, as a drag from
the equipment itself does. While a link is drawn — from a handle, or from the last piece in link
mode — the line is green where letting go would link and red where it
would not, the equipment under the pointer is tinted, and a note by the
pointer says what would happen: the link to be made, "already linked",
"a source takes nothing", "the building is not of the flow", or that the
equipment would become a station. A machine with a flow station standing
on it — as the sample plants have — counts as that station: a drop on the
machine, a click on it in link mode, a right click on it all mean the
station. An arrow of the flow clicked in the 3D view is chosen (drawn
orange) and **Delete** undoes the link, the equipment left as it is.
Arrows and handles are picked by how near the pointer is to them on the
screen, the same however near the view is.

A **right click** — in the 3D view or on a row of the tree — opens a
menu. On equipment of the flow: **다음 공정으로 연결** (every piece it
could send to, nearest first, with the distance),
**앞 공정에서 연결 받기**, **연결 끊기** (each of its links, or all), and
**역할 바꾸기** (source, station, buffer, sink, or out of the flow). On
equipment not yet of the flow: **공정 흐름에 넣기** with a role, or
**앞 공정에서 연결 받기** / **다음 공정으로 연결**, which make it a
station (a source, if the cell has none) and link it in one go. On an
arrow: **연결 끊기**, **방향 뒤집기**, **사이에 끼우기** (a piece put into
the link), and choosing either end. Walls, fences, columns and lights
offer only 선택 · 화면 맞춤 · 삭제; the floor offers link mode, the signs
and 화면 맞춤. The menu closes on a choice, a click outside it, or Esc.

The signs over the flow — each piece's name, a station's load and
bottleneck, a cycle's progress — are as big as they are in the scene from
afar, but never taller on the screen than a line of text, so that close
up they do not cover what they name. The toolbar's **보기** menu (or
**L**) hides them, the load discs and the flow's arrows left; the choice
is kept in the browser. 보기 ▸ **공정 흐름 화살표** (or **A**) shows or
hides the arrows of the process flow on their own. They are shown at first, and
the choice is kept in the browser too.

**Space** runs the simulation: nothing going, it starts the process flow
and every robot that has a program; anything going, it pauses it all;
paused, it goes on from there.
**+** and **−** make the simulation's clock a step faster or slower
(¼, ½, 1, 2, 5, 10, 20, 50, 100, 200 times).

The wheel zooms toward what is under the pointer — the equipment there,
or the floor —, the view and the point it turns about drawn in together,
so that it turns and pans about what is looked at, as far as it is near;
it stops short of what is there (a two-hundredth of the scene, 0.3–1 m)
rather than going through it or under the floor. Equipment not
yet of the flow is made so as it is clicked: a CNC machine or a moulder a
공정 스테이션 keeping its time (after asking: it was a robot cell's
machine), one with no role the 소재 공급 if it is the first, else a
공정 스테이션.

Once the flow has run, a disc over each station goes from green (idle)
through yellow to red (always at work or broken down), with its share of
the time; the busiest is marked **병목**.

### The site's drawing

**부지 도면** on the toolbar lays a plan of the factory (PNG, JPEG or WebP,
up to 8 MB) on the floor, to place equipment on: the first step of a
layout. Give its **실제 가로** (how many metres its width is) and it is
at true size; move it with **가운데 X / Y**, turn it, and make it fainter
with **진하기**. The view looks down on it when it is first laid. It is
kept in the project file (`apps/kynex/src/floor.rs`), so the project
stays one file.

### The library: placing equipment

The **라이브러리** tab, beside the scene tree, lists equipment to place as
thumbnails: each drawn from the piece at its usual size
(`apps/kynex/src/library.rs`):

- 로봇: UR10e + 이중 그리퍼, UR5e, UR3e, UR16e (UR3e·UR16e·UR5e는 Universal
  Robots의 `Universal_Robots_ROS2_Description` 기구학·관절 한계 값),
  유리 이송 로봇 (대형: a turning column, a carriage lifting on it, arms of
  1.2 and 1.0 m and a fork of four 1.8 m fingers that a 2.2 × 2.5 m mother
  glass lies on. Placed facing its tool beside a load port in a flow, it
  works while the station does, a sheet every six seconds: folded — it
  turns within 2.6 m — it turns to the cassette, reaches in over it (its
  wrist kept short of the cassette's edge), takes a sheet, draws back,
  turns to the tool and sets the sheet at its face. The sheet shows on the
  fork only while it carries one. Stand the tool's front 3.4 m from the
  robot and nothing it does touches the tool),
  ABB IRB 1600-10/1.45 + 이중 그리퍼, ABB IRB 1600 + 주행 트랙,
  Doosan M1013 + 이중 그리퍼(두산 `dsr_description2`의 관절·범위·속도.
  에뮬레이터에서 영점 플랜지 `[0, 34.5, 1452.5]`와 대기 자세가 같음을 확인),
  FANUC LR Mate 200iD/7L + 이중 그리퍼(ROS-Industrial
  `fanuc_lrmate200id_support`의 관절·범위·속도, 911 mm 도달. 영점에서
  면판이 월드 좌표계(J2 높이)로부터 `[550, 0, 475]` mm임을 시험으로 확인).
  IRB 1600은 ROS-Industrial `abb_irb1600_support`의 관절 원점과 축,
  ABB 제품 사양서의 관절 범위와 최고 속도를 따릅니다. 관절값이 컨트롤러와
  같은 방향을 가리키고 `tool0`이 컨트롤러의 플랜지라서, 교정 자세의
  플랜지가 ABB와 같은 `[[815, 0, 1186.5], [0.707107, 0, 0.707107, 0]]`로
  나옵니다(시험으로 확인).
- 툴: every robot carries the tool picked under **툴** in its inspector,
  on its flange (`tool0`): 없음, 2지 그리퍼 (one grip point), 이중 그리퍼
  (two), 진공 그리퍼 (a plate of four suction cups, one grip point),
  디버링 스핀들 (its burr's tip, the `tcp` link, 250 mm out on the
  flange's axis), 용접 토치 (the gooseneck bent 22°, the wire's tip the
  `tcp` link). Grip points come as grippers; a process tool's `tcp` is the
  robot's TCP. The tending robots carry the dual gripper unless told,
  the bare URs nothing. Changing a tool drops the roles of grip points it
  no longer has.
- 공작기계: CNC 선반, CNC 머시닝센터 (수직형).
- 성형기: 사출 성형기 (a 150 t class machine: clamp and mould behind a
  guard, injection unit with its hopper; length, width, height).
- 주변 장치: 투입 / 배출 팔레트 테이블, 로봇 받침대, 목업 장비 (a
  cabinet standing for whatever machine a block goes into: a band of its
  colour, a window, the hatch a block goes in at, a panel and a signal
  tower), 비전 검사기 (a table under an arch with a camera, its ring light
  and a screen).
- 물류: 벨트 컨베이어 (length, belt width, height; it runs the way its
  links do — linked on to something behind it, turned about —, as a corner
  one does, round the bend), AMR (a mobile base
  with a top plate to carry a load; length, width, height; 로봇 팔:
  다관절 로봇, a jointed arm on its front, reaching back over its load),
  AMR 정지 위치
  (a frame its size on the floor, an arrow the way it faces).
- 안전: 안전 펜스, 보호 가드레일 (yellow posts and two rails).
- 공장 내부 (`library/interior.rs`): 공장 벽체 (sandwich panels on a
  concrete curb, their seams showing, a band of windows or none), H형강
  기둥 (on its footing, its foot banded yellow and black), 바닥 구역 표시
  (통로 green with a dashed middle, 작업 구역, 위험 구역 bordered yellow and
  black, 보관 구역; lying just under the floor, so what stands on it does
  not touch it), 천장 크레인 (a double-girder bridge on its runway, the
  trolley and the hook hanging), 천장 조명 (high-bay lamps in a row), 셔터
  도어 (with its guards and bollards), 천장 배관 (pipes on T-supports in the
  colours of what they carry).
- 자동차 공장 (`library/automotive.rs`): 자동차 차체 (4.6 m, at its
  stage — welded steel on its skid, painted, or finished on its wheels,
  glazed, its lights in — in white, red, blue, silver or black), 차체
  용접 지그 (base, locating pins, clamps all round), 도장 부스 (white
  walls with a band of windows, plenum, exhaust stacks, grating, rails),
  도장 건조로 (insulated tunnel, air seals, burners and stacks), 의장
  라인 (slat conveyor, walkways, tool balancers overhead), 검사 라이트
  터널 (arches of light bars round a body).
- 디스플레이 공장 (`library/display.rs`): 클러스터 장비 (증착·식각: the
  front end and its load ports, a load lock, the transfer chamber and its
  process chambers round it, pumps, gas box), 트랙 (코터·현상기), 노광기
  (granite base, lens column, mask library), 습식 장비 (세정·식각·박리:
  tanks, rollers, exhaust hood), 카세트 스토커 (shelves of cassettes behind
  a window, its crane), 검사 장비 (AOI·어레이 검사: a gantry over a granite
  stage), 천장 반송 레일 (OHT: a loop overhead, vehicles on it), 스토커
  크레인 레일 (two floor rails on sleepers, buffers at the ends, the crane's
  lane marked). Each tool
  white with blue trim and its signal tower. 바닥 구역 표시 also comes as
  a 클린룸 floor.
- 반도체 공장 (`library/semiconductor.rs`): 종형 확산로 (its loading area,
  the tall furnace, the quartz tube seen through its window, gas cabinet
  and exhaust), 이온 주입기 (the ion source in its cage, the analysing
  magnet and its coils, the beamline, the end station), CMP 연마기 (three
  platens and their pads, heads and slurry arms under a cover, the
  cleaner), 웨이퍼 프로버 (EDS: the prober, its test head, the tester), 다이싱
  쏘, 본더 (다이 본딩 or 와이어 본딩: the gantry, its head or wire spool, the
  magazines), 몰딩 프레스 (platens on four tie bars, the loader), 테스트
  핸들러 (tray stackers, the docked test head, the tester). The front-end
  tools have two load ports at their front (−X), a FOUP's height up; the
  deposition, etch, photo and wet tools and the stocker are the display
  fab's. A flow piece's **형태: 로드 포트** is a load port's stand, 0.9 m,
  where a hoist sets a FOUP down.
- 산업 장비 (`library/interior.rs`): 지게차 (its forks at the height
  asked), 파렛트 랙 (bays and levels, loaded or empty), 파렛트 (박스 적재),
  드럼통 (파렛트), 작업대, 공구 캐비닛, 프레스, 공기 압축기, 제어반 (with
  its screen, buttons and stack light), 집진기, 용접기.

The conveyor, the injection moulding machine, the AMR and its stops come
with their roles and run (see below). The factory's interior and the
shop-floor equipment have none: they are there to be seen and laid out
round, and a robot's collision check sees them as it sees the rest.

Drag an entry onto the scene, or click it and then click the scene. It
lands on the floor, or on top of whatever is under the pointer (a robot
on its pedestal). Everything lands unturned; turn it afterwards.
Select a placed item, here or in the scene, and its gizmo is on it at
once, at the item's origin and along its own axes, whichever part of it
was picked: the equipment moves as one, as Visual Components moves a
component. The arrows and the rings are both on it, the rings beyond the
arrows' tips. Drag an arrow to move it along that axis, a square to move
it in that plane, in the snap's steps; drag the red, green or blue ring
to turn it about X, Y or Z — its X and Y tilt and its turn, in the angle
snap's steps. Several selected together turn about Z
only; Alt held as it is let go keeps it from snapping onto a connection
point. Turned, it is only set down as it is let go, not snapped onto a
connection point: a conveyor turned about its middle would otherwise be
turned straight back in line with the next, its end still near that
one's.

**Interact** (the hand on the toolbar, or `I`), as Visual Components'
Interact: the parts that move are dragged along their own way, within
their limits — a machine's door from shut to open (along its slide, or
round its hinge, as its door role says), a robot's joint about its axis
(the part dragged turns the joint that moves it). The pointer turns to a
hand over them, and the view stays still meanwhile. The layout does not
change: a door is left part open where it is let go (and a cycle will not
start until it is opened or closed), a robot is posed. As in Visual
Components, each drag is an edit to undo and redo (Ctrl+Z, Ctrl+Y) with
the others — and so are a robot jogged, sent to a point or posed by its
TCP handle; undoing a pose leaves the cell's parts as they are.
**초기 상태로** puts what was dragged back: doors shut, robots as placed. Changing where a
part is within its equipment — Visual Components' Modeling — is left to a
modeling program: the model made there comes in by **모델 가져오기**.
The inspector sets its position, turn and sizes by number too, and
**기즈모 끄기** turns the gizmo off (kept for the browser). Locked
equipment has none. Sizes change the item's shape, and the item keeps its
identities when they do.

Equipment comes with its roles. A CNC machine is a CNC to the cell, a
pallet table's plate is a pallet, and a tending robot's grip points are
grippers. Placed equipment is KYNEX's own: it is added to the scene KYNEX
shows, under identities Kreate never issues (`0xFFFE << 48` on), and kept
in the project file. With no Kreate session, as KYNEX runs by default,
the cell is laid out from the library alone.

### The cell: machines, pallets, grippers, parts

For a machine-tending cell, KYNEX keeps what each object is to the process
(`apps/kynex/src/cell.rs`). It stores this in the project file and does
not change the session's scene.

- **Roles**: select an object, then pick its role under **셀 역할** in the
  inspector:
  - CNC 장비: the object whose children include its door and chuck.
  - 투입 팔레트 / 배출 팔레트: pallets.
  - 그리퍼: a grip point on a robot link.
  - 안전 펜스: a safety fence.
  - 사출 성형기: the object whose children include its guard (`…door…`)
    and its mould (`…mould…`).
  - 컨베이어: a belt, a box whose top carries parts along its own X.
  - AMR: a mobile robot, with its top plate (`…top…`) below it.
  - AMR 정지 위치: where an AMR stops, facing the stop's X.
  - 포지셔너: a turntable, turned about its own vertical axis, with its
    top plate (`…top…`).
  - 포토센서: a beam from the object's origin along its own X, Y or Z.
  - 동작축: the object slides along, or turns about, an axis of its own:
    a stopper, a lifter, a shuttle, an index table.

  Settings start at industry-typical values (docs/roadmap-vs-visual-components.md
  §4): 90 s machining, 3 s door, 1 s chuck, 5 × 4 places 100 mm apart, and
  0.5 s grip. Roles are set in the inspector; those of a robot cell are
  listed as **로봇 셀: …** (a robot cell's 배출 팔레트 is no 배출 of the
  process flow). A CNC machine is the
  lowest object with a `…door…` and a `…chuck…` below it, an injection
  moulding machine one with a `…door…` and a `…mould…`, and a conveyor a
  mesh named `belt` or `…conveyor…`. Pallets are
  named `infeed` and `outfeed` (`투입`, `배출`). Grip points are robot links
  named `grip…` with no link below them.
- **Parts**: **소재 채우기** puts a raw part (Ø60 × 80 mm) on every free place
  of a pallet. Parts are KYNEX's own objects in the scene it shows. Their
  identities come from a range Kreate never issues (`0xFFFF << 48` on), so
  they keep their identities whenever the scene is rebuilt.
- **Gripping**: the robot card lists its grip points with **잡기** and
  **놓기**, and the TCP can be any of them. **잡기** takes the part within
  20 mm of the grip point. The part then moves with the gripper and is not
  counted as a collision; nor is a part a station is working on — a body
  under its welding robots — or one gliding from one place to the next. A
  flow part a robot does run into is named for what it is (차체, 블럭), not
  for the piece it is drawn with. **놓기** sets the part into a free pallet place or
  chuck within 30 mm, or leaves it where it is.
- **CNC machines run**: in the inspector of a CNC machine:
  - **문 열기/닫기** slides its door aside over the door time.
  - **척 물림/풀기** clamps the chuck. A clamped part cannot be gripped.
  - **가공 시작** runs the cycle, only with the door shut and a raw part
    clamped. When the cycle time is up, the part in the chuck is finished.

  The door, the chuck, the part in the chuck and the cycle's progress
  are shown as they change.
- **Injection moulding machines run** much as CNC machines do, but make
  their parts themselves. **성형 시작** runs a cycle (30 s; 1.5 s guard)
  with the guard shut and the mould empty. At its end a moulded part
  stands on the mould, for the robot to take out: open the guard, wait for
  it, grip, close, start again. The program's rows offer a moulding
  machine's own commands and signals (가드 열기/닫기, 성형 시작, 성형 완료).
- **Conveyors carry**: a part on a belt goes along it at the belt's speed
  (0.2 m/s), up to its end or the part ahead. A part let go over a belt
  stands on it. Its settings:
  - 소재 공급 간격: every so many seconds a raw part is put on at its
    start, if there is room (0: none).
  - 끝에서 치움: a part reaching the end is taken away and counted, as at
    an outfeed (1: yes).
  - 방향 반전: a belt runs the way its links do; set, it runs the other
    way, for where the links alone get it wrong — fed and emptied from
    the same side.

  A program waits for a part with the conveyor's signal 부품 도착, its
  sensor at the end. A scenario comparison counts the parts taken away at
  a conveyor's end as delivered.
- **AMRs drive** to stops: they turn to face the stop, drive there
  straight (1 m/s), and turn as the stop faces (1 rad/s). They pull away
  and brake at their **가감속** (500 mm/s² for one newly placed; 0, as in a
  project from before it, is at full speed at once), slowing for what each
  leg ends at. In the
  inspector of an AMR, a button for each stop sends it there. In a
  program, **AMR 주행** sends it, and a wait for **AMR 도착** holds the
  robot until it is there. A part let go over an AMR's top plate stands on
  it and rides along. The timeline shows each AMR's driving.
- **Positioners turn** (90°/s unless set otherwise): in the inspector, →
  0° and → 180° turn one; in a program, **포지셔너 회전** turns it to an
  angle from where it was placed, and the robot waits until it is there.
  What stands on its plate turns with it. For ABB it is the external axis
  after the robot's own, turned with `MoveExtJ` (a mechanical unit to set
  up on the controller); a UR or a Doosan has no such axis, and the
  program says where it is to be turned, as a comment.
- **Sensors and axes** (library group **센서·동작축**: 포토센서, 스토퍼,
  리프터, 직선축, 회전축). Any object can take these roles too.
  - A photo sensor's beam is drawn in the scene: green while clear, red
    while a part breaks it. Its signal is **감지**.
  - An axis goes to its far end on **전진** and back on **후진** over its
    동작 시간. It slides by its 행정 along its own X, Y or Z, or turns by
    its 각도 about that axis through the point picked. Its signals are
    **전진 끝** and **후진 끝**.
  - What stands on an axis's top goes with it, and a part let go over its
    top stands there.
  - An axis raised across a belt holds the parts behind it, as a stopper
    does. Lowered, they go on.
  - The inspector has 전진/후진 buttons. In a program, **장비 명령** gives
    the commands, and **신호 대기** or a **만약/반복** condition waits on
    or tests the signals. Each signal can be wired to the controller's I/O
    and to a PLC like a machine's.
- **Process flow** (as Visual Components' process modelling;
  `apps/kynex/src/cell/flow.rs`). Library group **공정 흐름**: 소재 공급,
  공정 스테이션, 버퍼, 배출. Any object can take these roles too.
  - 소재 공급 puts a part in every 공급 간격, as long as the place it sends
    to has room. 공정 스테이션 works on a part for its 처리 시간; with
    투입 수 above 1 it assembles, with 배출 수 above 1 it disassembles.
    버퍼 holds up to its 용량 in turn. 배출 counts parts and takes each
    one's lead time from its 소재 공급.
  - **다음 공정** in the inspector sets where each one sends its parts. A
    part goes to the first with room, taking turns, at the sender's 이송
    속도. A station holds what it made until there is room ahead, and
    starts nothing meanwhile (blocked). Blue arrows in the scene show the
    routing.
  - The clock stops at each moment something happens — a cycle done, a
    part arrived, a breakdown, a rest over — and what follows from it
    follows at that moment (`cell/events.rs`, `engine.rs`). So a run gives
    the same figures at any speed and at any frame rate, in the view and
    in a comparison.
  - The run badge runs the flow on the simulation clock. The timeline
    panel's 공정 흐름 bar shows parts out, parts an hour, parts in process and lead time (mean,
    least, most). Each station gets a lane in the timeline: working,
    blocked, idle, and its utilization. Robot programs can run alongside.
- **Variation, breakdowns and scrap** in a process flow, so that results
  carry the spread a real floor has:
  - **시간 분포** for a source's 공급 간격 and a station's 처리 시간:
    고정, 균등 ±폭, 삼각 ±폭, 정규 σ, 지수 (about the mean alone), or
    로그정규, 감마 or 와이블 with their σ. The random numbers come from a
    seed, so one seed gives one run, the same each time.
  - **실측 시간으로 분포 맞추기**: times measured on the floor, pasted in
    seconds, and which distribution they fit best, each said to fit or
    not (Kolmogorov–Smirnov, at 5 %). **적용** sets it.
  - A station's **고장 간격 평균** (MTBF, time at work between
    breakdowns) and **수리 시간 평균** (MTTR), both exponential unless
    told otherwise: **고장 형상** is the Weibull's shape (over 1, it fails
    as it wears; under, when new), and **수리 변동** how much repairs vary
    (their deviation, in % of the mean). Broken
    down, it pauses its cycle. It shows 고장 · 수리 중 and a red 고장
    span in the timeline.
  - **불량률**: that share of what a station makes is scrapped. It is
    counted and goes no further.
  - **OEE** per station: availability (time not broken down) ×
    performance (its mean cycle for each part made, over the time it
    could work) × quality (good of all made). Shown in the inspector,
    the 통계 tab, the CSV and the report.
  - **시나리오 비교 → 반복**: 3, 5, 10 or 20 runs, each with its own seed.
    Parts an hour and lead time are shown as mean ± the 95 % confidence
    interval (Student's t). `kynex compare --reps N` does the same.
    **±5 % 될 때까지** (2 %, 1 %) runs each until the interval is that
    narrow, up to 100 times (`--precision`).
  - **시나리오 비교 → 변수 탐색**: pick a component, one of its
    settings (a station's cycle, a buffer's capacity, a source's feed,
    MTBF…) and up to 12 values. The cell as it stands runs at each value,
    as long and as often as set above, and the table and chart give parts
    an hour (± its interval), lead time, bottleneck and part cost at
    each: where more buffer stops paying, how fast a station must be.
- **Products, calendar and warm-up** in a process flow:
  - Products A to F. A source's **제품 비율** draws each part's product
    by its weight. Parts are coloured by product.
  - A station's **품종별 처리 시간** gives each product its own time
    (blank: the station's own). **품종 교체 시간** is added when it
    takes a part of another product than the last.
  - In a source's or station's inspector, each link's product buttons
    say which products go that way. None picked means all.
  - In the flow bar, **근무 / 휴식** (minutes) runs the flow in turns:
    at rest nothing comes in or is worked on, the timeline shows 휴식,
    and rest is left out of OEE's planned time. **워밍업** (minutes)
    leaves the start out of every figure, the timeline and the scenario
    comparison included, so only the steady state counts.
  - The flow bar and summary count parts out by product.
- **Conveyors, batches and racks** in a process flow:
  - **코너형 컨베이어** (물류): a curved belt turning left a quarter
    turn at its 회전 반경 to the belt's middle (a project that set it
    another way, right or 30–180°, keeps it). Its ends snap onto straight conveyors' as theirs do, the next
    turned the way the corner's end runs. Parts ride round the curve at
    the belt's pace, turned with it, as long as its middle's arc.
  - A conveyor can be picked as a 다음 공정. Its parts go onto the belt at
    its start, one at a time, and ride it with the belt's own pace and
    queueing. At its end they go on to the conveyor's own 다음 공정, so
    belts can merge (several sending to one) and divert (one sending to
    several, by room and by product).
  - A buffer's **보관** counts the parts on it, those sent on but still
    standing there for an AMR, a person or a robot to take included
    (운반 대기 in its inspector); a sink's sign counts the parts that have
    reached it (**배출 n개**).
  - An AMR's **적재량** and an operator's **한 번에 드는 수**: parts
    waiting to go from one place to the same place are carried together,
    up to that many, side by side. An AMR waits to fill its load before it sets
    out — at most its **모아 싣기 최대 대기** (seconds from the first part
    waiting, 60 unless set; 0 sets out at once) —, then goes with what
    there is.
  - **Robots in the flow's picture**: a robot is drawn as a place in the
    flow that parts pass through, not stop at. Link a piece to the robot
    (the robot takes its parts) and the robot to pieces (it puts parts
    into them): belt → robot, robot → CNC 1 and CNC 2, CNC 1 and CNC 2 →
    robot, robot → out belt. Many arrows into a robot come out of it as
    one, so two machines' parts leave by one arrow. The links the robot
    carries are worked out as a robot tending machines works: the pieces
    it both puts parts into and takes them from are the machines it
    serves; a part from a piece that only feeds it goes into those
    machines, and a part out of one of them goes to the pieces it only
    puts parts into. Serving no machine, it carries from each piece to
    each other. In link mode each robot has a purple sign over it, seen
    through the machines in front of it: click it, drop a handle on it,
    or drag from it like a handle. Right-click a robot for **가져올 곳**
    and **넣을 곳**, ticked as they are. A robot, or the pedestal or
    table it stands on, never takes a flow role; a project that gave it
    one, or that named a robot on a link, is redrawn through the robot
    when opened.
  - **How parts go along a link drawn between two pieces (운반)**:
    right-click its arrow, **운반**: 직접 (by themselves), AMR, 작업자,
    로봇 (any robot that reaches both ends), or **로봇 …을 거쳐**, which
    redraws the link through that robot; the menu says whether each robot
    reaches both ends. Arrows are blue for 직접, green for AMR, yellow for
    작업자 and purple for robots; red, with ⚠ 안 닿음, where the robot
    cannot reach. A project saved with the old 보내는 방법 on a piece has
    it given to each of that piece's links when it is opened.
  - **Link numbers**: each arrow is numbered by its step from the
    sources, 1, 2, 3. Where the way splits, each branch gets its own
    number after the step, 2-1 and 2-2, kept along that branch (3-1,
    3-2) until the branches meet again (4). Several sources are told
    apart the same way.
  - **Linking by drag and drop**, in link mode only — **Shift+C** (or
    the toolbar's 연결 모드 button) turns it on and off; Esc ends it.
    Press on equipment, drag, and let go on the next: one arrow. Then
    the same again for the next step; link mode stays on, a sink
    reached or not. Out of link mode a drag on equipment turns the view,
    as anywhere, and no handles or arrowheads are dragged. In link
    mode a drag that starts on the floor turns the view as ever, one on a
    gizmo's arrows (or rings) moves or turns the equipment — its middle,
    over a selected item's body, is the body's: a drag there links —, and
    a press let go without moving is a click. A link's number sign can be
    clicked or right-clicked for its link, as its line can. Links to
    equipment since deleted are dropped the next time that piece's links
    change, rather than refusing the change. A piece given a role out of
    the flow (a robot cell's 배출 팔레트, say) loses its links at once,
    which the flow could not send along; what a robot or an AMR puts into
    it is kept, unworked, and works again once the piece has a flow role
    (배출) back. What a link is let go on is not selected, so its gizmo never
    stands in the way of the next drag. Pointing at equipment also shows
    an orange handle over it, to drag from in the same way. Equipment not yet in the flow joins it as
    the drag ends (the first supply, else a station), and so does what it
    is dropped on. Drag an arrow's head onto other equipment to move the
    link there, keeping its 운반 and share; let it go on nothing and the
    link is undone. A link just made is drawn bold and green for two
    seconds, so it is seen at once among the signs.
  - **AMRs in the flow's picture**, as robots are: drag from equipment
    onto an AMR (the AMR takes its parts) and from the AMR onto
    equipment (it puts them there). Each arrow is drawn as it is let go,
    green, into and out of the AMR, following it as it drives. The links
    it carries are worked out as a robot's are, carried by the fleet:
    whichever AMR is free, the drawn one standing for them all (a link
    named to one AMR in its 운반 menu is that AMR's alone). Dragged from a sink (배출), the sink becomes a buffer that
    sends its parts on. Right-click an AMR for 가져올 곳 and 내려놓을 곳.
    Drag from an AMR onto a robot and the robot unloads it: the AMR
    drives to the stop nearest the robot and stands there, the part on
    its top plate, until the robot has gripped it and put it where the
    robot's own arrows go (a robot tending machines, into them). The
    AMR is free for other work once the part is off. The other way
    round, drag from a robot onto an AMR: when the robot has a part for
    it, the AMR is called to the stop nearest the robot; once it stands
    there the robot puts the part onto its top plate, and the AMR
    carries it on to where its own arrows go.
    A link's 운반 menu also names each AMR, beside 빈 AMR 자동; a project
    whose links named an AMR has them drawn through it when opened. An
    AMR stop or an operator never becomes a place in the flow.
  - **Splits and merges**: where one piece sends to several, a
    **⑂ 분기** sign stands at the fork; where several send to one, a
    **⑃ 합류** sign. Click (or right-click) a split's sign to choose how
    parts are shared out: 번갈아, 대기 적은 곳, 무작위, or **비율**
    (asked as 7:3, in the order the menu lists the ways), whose
    percentages are drawn on the arrows. By 비율 the way furthest behind
    its share is waited for while it is full, so a fraction that must go
    one way (a rework loop, say) does. Click a merge's sign at a station
    for **도착 순** (parts as they come, 투입 수 at a time) or **조립**:
    one part from each way into it, made into one, with room kept for
    each way apart so a quick way never fills the station while it
    waits for a slow one. Both are also the station's and the sender's
    **합류 방식** and **다음 공정** settings.
  - **운반: 로봇**: an idle robot with a grip point carries the
    part, with no program written. It is the robot the link names, or,
    for any, the nearest such robot that reaches both places. KYNEX solves the arm for above the part, at it,
    above where it goes and there, with the grip point turned as it
    stands now (a robot waits with its tool down). It runs that as a
    program: down, grip, up, over, down, let go, up. The part goes on
    once put down. The robot's lane in the timeline shows the work.
    The flow is simulated for its efficiency: the robot's way is not
    checked for collisions or interference, and parts go exactly where
    the links say. Out of reach, the flow bar says where, and the part
    waits for a robot that can. Once every robot with a grip point has
    found the place out of its reach, the part still goes along its link,
    without a robot, in the time a robot would take (half a metre a
    second, two seconds to grip and let go); the place's sign and state
    say 로봇 안 닿음 and why, and its arrow is red.
  - A station's **동시 투입 가능 수**: the most parts it holds at once,
    waiting, at work and done, those on their way counted. 0 leaves it
    as it suits the station: one for a machine with a chuck or mould and
    a door (a CNC, a moulding machine), else as many as 대기 자리 lets
    wait. It is never fewer than 투입 수. It counts the flow's parts: a
    glass cassette or a FOUP of many sheets or wafers is one. The
    station's state line shows how many are in it against the limit
    (장비 안 n/한도).
  - A flow piece's **장비** (공정 「…」의 장비): the placed machine it
    stands for, such as a cluster tool whose process is a station at its
    load port. Picking that machine shows the piece's role and settings.
    The demos have each process on its machine this way. A flow piece
    set inside a machine with no role of its own is found the same way.
    While such a station works, its part is shown inside that machine,
    which is drawn see-through, as a stocker is.
  - Over each station, once the flow has run, a status sign: its state
    (RUN, IDLE, DOWN, 보전, BLOCKED) in its colour, the share of the time
    it worked (가동), the cycles it has done (처리) and the parts in it
    against its limit (안). A buffer's says how many it keeps.
  - A station's **보전 간격** and **보전 시간**: planned maintenance. After
    that many seconds of work it stops, once its cycle in hand is done,
    for that long. The time is a planned stop, left out of OEE's planned
    time, and shows as 보전 in the timeline.
  - Over the view, a badge shows whether the run goes (실행 중, a pulsing
    green dot) or not (정지) and the clock's speed, with − and + to
    change it. Opening or reloading the page stops the run and sets 1×.
  - A buffer's **꺼내는 순서**: first in first out, or last in first out.
    Library **랙 창고**: a pallet rack whose parts sit on its shelves,
    ten to a shelf, the lowest first (more, in closer rows, if it holds
    more than ten a shelf: each part still in a place of its own). Its **랙 형태: 슬라이드 랙** has roller
    lanes front to back, guides between them and a stop along the front,
    its lowest shelf at a waist's height (0.6 m) and the others 0.7 m apart.
    A rack's **폭** sets how wide it is (1.2 m to start with). A slide rack's
    lanes stay in its middle, so a wider one puts its posts out of the way
    of a robot's arm swinging past.
  - A source drawing its products **from a bag** (`policy` 1): the mix in
    a bag, shuffled, filled again once empty. The products still come at
    random, but never more than a bag off the mix. Use it where two
    products are put together one of each.
- **Orders, kanban, dispatch rules and trends** in a process flow:
  - A source's **주문표 → CSV 불러오기**: a line per order, `release
    (minutes), product (A–F or 1–6), quantity, due (minutes, may be
    empty)`. A heading line is passed over. The source then releases
    each order's parts as its time comes, instead of by 공급 간격. The
    flow bar shows orders done, on time, and the mean lateness of those
    that were not.
  - A source's **칸반**: no new part goes in while that many of its own
    are still in the flow. It pulls, rather than pushes.
  - **분기 방식** on a source, station or buffer: 번갈아 (in turn,
    the first with room), 대기 적은 곳 (the one with the fewest waiting
    and coming), or 무작위.
  - The 통계 tab draws parts in process (WIP) and parts out an hour as
    they went over the run. The CSV carries the orders' figures.
- **AMR lanes and traffic** (`apps/kynex/src/cell/fleet.rs`).
  - Each AMR stop has its number over it (P1, P2, … as its name ends).
    In link mode (Shift+C) drag from a stop — its number or itself —
    onto another: a lane one way, drawn as an arrow; drag back the other
    way, or right-click the lane, for both ways. A lane's right-click
    menu sets it 양방향, either way one way, or cuts it; click it and
    Delete cuts it too. Each lane is set on its own, the others as they
    were (`{"op": "amr_lane", "from", "to", "way": "both"|"to"|"from"|"none"}`).
    A stop has lanes with four other stops at most, either way, as a
    crossroads does. A fifth is refused and the lanes stay as they were.
    A project saved with more is read as it is, and its stop only gets no
    more.
  - In an AMR stop's inspector, **AMR 경로** links it to other stops. Links
    go both ways and are drawn in orange. Through the request
    (`{"op": "amr_lanes", …, "oneway": true}`) a link goes one way only,
    from the stop to those named: a loop driven one way round, where two
    AMRs never meet head on. Sent to a stop, an AMR drives to
    the nearest stop on the lanes, then stop by stop the shortest way.
    With no lanes it drives straight, as before. A stop the lanes do not
    reach is refused.
  - Traffic: an AMR holds the stop it stands at or drives to. Another
    waits before driving to a stop that is held, and goes on once it is
    let go. Two AMRs driving at each other along one lane would wait for
    ever, so lay lanes one way round or give them a passing place.
  - A link with **운반: AMR** has each part fetched by an
    AMR, as a fleet manager gives the work out: of the AMRs free and the
    parts waiting, the nearest pair along the lanes first, then the next.
    It drives to the stop nearest the sender (within 4 m),
    loads for 5 s, carries the part on its top plate to the stop nearest
    where it goes, and unloads for 5 s. The flow bar shows the transports
    in hand and any problem, such as no stop near a station. Each AMR's
    lane in the timeline shows its driving and its utilization.
  - **Battery**: an AMR's 배터리 (minutes of driving on a full charge)
    runs down as it drives. Below a fifth it takes no new part; free, it
    drives to the
    nearest stop marked **충전소** and charges there, at 완충까지 충전
    시간, until nearly full. It takes no work meanwhile. Its inspector
    shows the charge, and the timeline shows 충전.
  - **Head-on**: two AMRs each waiting for the stop the other holds are
    got apart. One goes round another way if the lanes have one, or
    steps aside to a free stop next to it and lets the other by. Only if
    neither can does the flow bar say so.
  - **Parking and giving way**, while the flow runs: an AMR with nothing
    to do drives to the nearest free parking stop — a stop at a lane's
    end (linked to one stop only), no charger and no flow piece's stop —
    if the lanes have one. One standing with nothing to do on a stop
    another must pass moves aside to a free stop next to it. An AMR sent
    to a stop by hand, out of a flow, stays where it was sent.
- **Recipes and stockers**: a source's recipe
  (`{"op": "flow_recipe", "object": <source>, "steps": [<stations>],
  "repeat": n}`) is the stations its parts go through in order — a tool as
  often as the recipe names it, all of it `repeat` times — as a display's
  glass goes back to the same tools for each of its masks. A buffer with
  **dispatch** (`"dispatch": 1`) is a stocker: it sends each part to the
  tool of its next step, the tools link back to it, and a part whose recipe
  is done goes on as the stocker's own links say. It sends whichever part
  has somewhere to go, not all of them held up behind one whose tool is
  full. Sheets in a stocker stand in cassettes, twenty to a stack. A
  stocker with a **crane** (`"rail": 1`) carries them on a rail down the
  bay, along its length through it: a cassette sent into the stocker, or
  out to its recipe's next tool, goes across onto the rail, along it and
  across off it to the load port, the move as long as that way, and is
  drawn on the crane (a carriage on the rails, masts, the table it rides
  on); one sent on once its recipe is done leaves the bay without it. Lay
  the rail with the library's 스토커 크레인 레일 through the stocker's
  dock. A stocker served by **overhead hoists** (`"rail": 2`), as a
  semiconductor fab's is: a FOUP sent into it or out to its recipe's next
  tool goes straight up to the hoist's rail (its middle 4.3 m up), along it
  and straight down onto the load port, the move as long as that way,
  drawn under the hoist's vehicle; hang the library's 천장 반송 레일 5.35 m
  up over the load ports. Without either, cassettes and FOUPs go overhead
  in an arc. Release no faster than the stockers
  can take — a source's **kanban** — or a full stocker and tools that cannot
  hand back what they finished lock each other up.
- **How fast it runs**: **배속** in the flow bar (and in a robot's
  program bar, the same clock) runs the factory at 1 to 300 times real
  time: a shift in a couple of minutes. However fast, the cell is worked
  out in steps of at most 0.2 s of its clock, so nothing jumps past where
  it should stop.
- **Work in hand**: over each station at work, a pie fills as its cycle
  goes, its per cent in the middle; a station not at work shows none. It
  holds still while the station is down or resting.
- **Seen through what hides it**: equipment standing between the view and
  a product of the flow — a car body in a paint booth or an oven — is drawn
  see-through while it does, and as it was once it no longer does. A
  building's walls (공장 벽체, 롤 셔터) are drawn see-through whenever the
  view is from outside them: the near side cut away as the view goes round,
  the far side standing.
- **What the parts look like**: a source's or a station's **부품 모양**
  (부품, 차체 (BIW), 도장 차체, 완성차, 유리 기판, LCD 패널, LCD 모듈,
  유리 카세트, FOUP, 웨이퍼, 반도체 패키지 — a tray of chips —, 블럭 — a
  6 cm cube in its product's colour, A yellow, B blue, E red —, 조립 블럭 —
  the two blocks an assembly put together, side by side, each in its own
  colour) is
  what its parts look like once
  it has made them, so a car can be seen going down its line as it is
  built: a car body drawn at its stage — the painted ones in five colours
  in turn — in line at a station, the one worked on at it and the others
  behind, in lanes in a store, facing the way it goes. A flow piece's
  **형태: 바닥 표시** is a mark on the floor, a body's size, in place of a
  table: placed in a jig, a booth or on a line, the body rides through it.
  **형태: 지그** is a small steel fixture on a post, 0.3 m square, its top
  at a bench's height.
- **Operators** (library 공정 흐름 → 작업자, or the role 작업자 on any
  object). The library's is drawn as a person at work, 1.75 m: safety
  shoes, work trousers, an orange safety vest with reflective bands,
  arms bent before the body where a part is carried, and a hard hat. It
  moves as it goes: walking, its legs swing from the hips, the one behind
  bent at the knee, and its arms swing against them (not while it
  carries a part); at work at a station, its hands go to and fro. An
  operator walks at 걷는 속도 (1.2 m/s), straight, and goes
  round others.
  - A station with **작업자: 작업자 필요** starts a cycle only once an
    operator is at it. When a part is ready, the nearest free operator
    walks to the front of the station, works there for the cycle, and is
    free again where they stand.
  - A link with **운반: 작업자** has the nearest free operator who may carry it
    fetch the part,
    pick it up (2 s), carry it at waist height to the front of where it
    goes, and put it down (2 s).
  - Each operator gets a lane in the timeline: 보행, 작업 and idle, and
    their utilization. An operator always busy is the line's bottleneck.
  - **맡는 공정** in an operator's inspector: the stations they may work
    at. None picked means any. One kept to stations carries only the
    parts that come from or go to them; one free to work anywhere
    carries any.
  - **근무 시작 / 끝** (hours of the day, the flow's start being 0:00):
    off shift they take no new work, and the timeline shows 근무 외.
    The same start and end means all day.
- **What the line costs**
  - **투자비** (만원) in an item's inspector: what it costs to buy and
    install. An operator's **임금** (원/시) is their wage.
  - In the 통계 tab, **연간 가동** (hours a year, 4000 if empty),
    **감가** (years, 5 if empty) and **부품당 이익** (원: what a part
    brings in above its material).
  - After a run the 비용 cards show the investment; the cost an hour
    (write-off over the years plus wages); the cost a part, at the
    rate the run made them; and the years to pay the line back from
    what the parts bring in less the wages.
  - Scenarios list each one's 투자비 and 개당 원가, in the table and
    its CSV, to weigh a faster line against what it costs.
- **A robot on a track** (ABB IRB 1600 + 주행 트랙: 3 m of travel, 1.6
  m/s): the track is its first joint, jogged and solved with the arm. On
  a line or an arc the track goes evenly from end to end, as the
  controller moves it, and the arm keeps the tool on the line. Its RAPID
  gives the track as external axis a, in millimetres, in every target's
  `extax`, and its targets in the frame the track stands in. URScript and
  DRL refuse a robot with an axis outside the arm.
- **Parts go with their equipment**: move a pallet table, a machine or a
  conveyor in the library and the parts on it go with it; remove it and
  they go too.
- The demo cell (`cargo run -p kynex-link --example cnc_cell`) has a UR10e
  with a double gripper on a pedestal, two CNC machines, an infeed and an
  outfeed pallet, and a fence.

### Collisions

KYNEX checks each robot's links against everything else in the scene,
and against the robot's own links (`crates/kynex-collide`).

- **Live**: parts in contact at the pose shown turn red, the contact
  point is marked, and the robot card lists the pairs (**충돌 N곳**). The
  check runs on every scene change, so it covers jogging, programs
  playing and robots moving in Kreate. The red parts and points show
  only with the toolbar's 보기 ▸ **충돌 표시** (K) on; it starts off,
  and the browser remembers the choice. The robot card lists the
  pairs either way.
- **Along a program**: each move is checked every 20 ms. The first
  contact in a move shows under it, for example
  `충돌: tool0 ↔ pallet (0.17 s)`. The rest of the scene stands where the
  session has it.
- A robot collides with its collision meshes (`RobotPart::Collision`,
  from the URDF) where it has them, and with its visible meshes where it
  does not. Two links joined by one joint are not checked against each
  other, because they always meet at the joint.
- The check is exact on the triangles. A surface has to pass more than
  10 µm into another to count, so parts resting flush do not collide.
  A mesh wholly inside another, with no surfaces crossing, is not seen.
  Along a path, the surfaces cross on the way in, so the path check
  still catches it.
- **Clearance**: a move that touches nothing but brings the robot within
  20 mm of the rest of the cell shows how near, under it, for example
  `근접: forearm_link ↔ door 12 mm (0.40 s)`: a margin for the cell as
  built against the cell as drawn. The distance is exact on the
  triangles.
  - Around where a gripper works, at a point a grip or a release follows
    and leaving one after, nearness is the work: within 0.2 m of the grip
    point it is not warned of. A tool going into a machine's door is
    still checked away from the chuck.
  - A robot's base, which rides on no joint, is not checked: it stands on
    its pedestal.
  - The check runs across the cores: some 30 ms for the M1 program.
- Cost: a scene without robots costs a scan of its objects. With robots,
  only the obstacles whose boxes reach the robots' space are tested.
  `kynex bench` measures it (`contacts`, `+arm`). With one arm, a check
  took 1.8 ms at 5,000 parts and 28 ms at 50,000. The live check waits
  at least three times as long as the last check took before running
  again, so a large scene keeps up with its updates. The last change is
  always checked once the scene goes quiet.

The demo session also has a UR5e beside the pallet. It does not move on
its own, so you can program it.

The page sends its requests as JSON to `POST /robot`:
`{"op": "jog", "robot", "joint", "position"}`,
`{"op": "ik", "robot", "tool", "offset", "position", "rotation"}` and
`{"op": "release", "robot"}`, and for programs `teach`, `retouch`, `edit`,
`delete`, `close`, `clear`, `goto`, `play`, `stop` and `urscript`. Programs reach
the page as the `programs` event, and the pose and playback as `pose`.
Identities are strings, positions are in
metres and radians, and `rotation` is a quaternion `[x, y, z, w]` (or
`null` for position only). The server takes only `application/json`
bodies. That way, a page on another site cannot post a pose without
first asking the browser for permission, and this server never grants
it.

To try the viewer without Kreate, start a demo session. `demo_session` has
a robot on a track and a UR5e; `cnc_cell` has the machine-tending cell. It hosts a
Kreate-compatible session with a robot on a linear track that keeps moving:

```
cargo run -p kynex-link --example demo_session -- --key demo
cargo run -p kynex -- view 127.0.0.1:7878 --key demo --open
```

## PLC (virtual commissioning)

The cell's machines can be run by a PLC's program instead of the robot's,
to try the PLC's logic before the machines exist (`apps/kynex/src/plc.rs`).
KYNEX is a client of the PLC, as Visual Components is, over **Modbus TCP**,
**OPC UA**, **Siemens S7** or **LS ELECTRIC XGT**:

- **PLC** in the toolbar: Modbus TCP or OPC UA, the PLC's address and
  port (502 or 4840 by default), Modbus's unit or the OPC UA endpoint's
  path (`/freeopcua/server/`), and **연결**. Where the PLC is is kept in
  the project file, but opening a project never connects: someone presses
  연결 each time. The dot on the button is green while KYNEX exchanges
  with the PLC, every 50 ms; addresses the PLC would not read or write
  are listed beside it, the link going on with the rest. The link and the
  addresses are changed only from the computer KYNEX runs on: a viewer
  shared with `--lan` refuses them from elsewhere, and with them program
  steps on PLC signals and taking a scenario back. While linked to a PLC,
  another computer only watches: everything it asks to change is refused,
  as anything that changes the cell can change what reaches the PLC.
- **PLC 주소** in a machine's inspector, for each command and each state:
  over Modbus a coil's number (from 0, as Modbus addresses them), over
  OPC UA a Boolean variable's node id (`ns=2;s=Lathe.Open`, `ns=3;i=1001`;
  a number read as a Boolean, on when it is not 0). A command — 문 열기,
  척 물림, 시작 … — is given as the PLC turns it on; a state — 문 열림, 척
  물림됨, 척 풀림됨, 완료 … — is written as it changes. Machines may share
  a command's address (each takes it); a state's address shared by two is
  on only when both say so, and is warned of. A command the machine
  cannot take (a door while machining) is shown beside the link's state.
- Siemens S7: KYNEX's own client (`apps/kynex/src/plc/s7.rs`), over
  ISO-on-TCP (port 102) to the CPU's rack and slot (랙·슬롯: 0 and 1 for
  an S7-1200/1500, 0 and 2 for an S7-300). Addresses as TIA Portal writes
  them, German or English: `DB1.DBX0.0`, `DB1.DBB2`, `DB1.DBW2`,
  `DB1.DBD4`, `M10.0`, `MW10`, `I0.0` (`E0.0`), `Q0.0` (`A0.0`). A bit is
  written alone. A word or double word is signed, and a bit's state, read
  from a byte or word, is on when it is not 0. On an S7-1200/1500, allow
  PUT/GET in the CPU's protection settings and turn off the data block's
  optimized access. Otherwise the CPU refuses, and KYNEX says why beside
  the address.

  Checked with python-snap7's free S7 server (`tools/plc/check.py
  --protocol s7`): a lathe ran three cycles from the PLC program, every
  step within 0.12 s of the lathe's own time. That server writes a bit as
  its whole byte, unlike a CPU, so that check uses a byte per signal.
  Single bits are checked against a test CPU in the unit tests.
- LS ELECTRIC XGT: KYNEX's own client (`apps/kynex/src/plc/xgt.rs`) for
  the XGT dedicated protocol of the FEnet Ethernet modules and the XGB's
  built-in Ethernet (TCP port 2004): XGK, XGI, XGR and XGB. Addresses are
  direct variables as XG5000 writes them: `%MX100` (a bit), `%MB10`,
  `%MW10` and `%DW100` (words, signed), `%MD20` (a double word),
  `%QX0.0.1` on XGI. Up to 16 of one size go in one request. A variable
  the PLC refuses is shown with its error code. Not yet checked on a real
  PLC: there is no free LS simulator. The frames and their answers are
  checked against a test PLC in the unit tests.
- OPC UA: KYNEX's own client (`apps/kynex/src/plc/opcua.rs`). **보안**:
  none (the `None` policy), or Basic256Sha256 signed, or signed and
  encrypted (`plc/secure.rs`, on the RustCrypto crates: RSA-OAEP and RSA
  PKCS #1 v1.5 for opening the channel, AES-256-CBC and HMAC-SHA256 for its
  messages, P_SHA256 between). KYNEX makes its own application
  certificate the first time it needs one (RSA-2048, application URI
  `urn:kynex:client`) and keeps it with its key in `%APPDATA%/kynex/pki`;
  the panel shows its thumbprint, for the PLC's administrator to trust.
  The server's certificate is trusted on first use: its thumbprint is
  kept in the project, a server with another refused, and **다시 믿기**
  forgets it. **사용자** and **비밀번호** log in as a user (anonymous when
  empty); the password, encrypted for the server as its policy says, is
  held in memory only, never saved, and kept only for the same server and
  user. A server that would take it unencrypted is refused unless the
  channel itself is encrypted. On a kept channel, the server's session
  signature is checked, and every answer must be this channel's, newer
  than the last and for the request sent: none is taken twice.
- **신호** in the PLC panel: signals besides the machines', each a name,
  a direction (PLC → KYNEX, or KYNEX → PLC), a bit or a number, an
  address (over Modbus a bit is a coil, a number a holding register,
  signed 16-bit; over OPC UA a number is written in the variable's own
  type, read once to learn it), and what it is tied to. PLC → KYNEX: a
  robot's program started, or stopped, as it comes on; or nothing, for
  programs to wait on. KYNEX → PLC: on while a robot's program runs, on
  once it has run to its end, a machine's count of cycles; or nothing,
  for programs to set. The table is applied whole (**적용**), kept with
  the PLC's settings in the project file, and shows each signal's value.
- Robot programs: **+ 동작 → PLC 신호 쓰기** sets a signal of the cell's
  to a value; **PLC 신호 대기** holds the robot until a signal of the
  PLC's reads a value. A signal no longer in the table stops the run with
  an alarm. Exported to a robot controller, they are comments: the PLC's
  signals are the cell's, to be wired to the controller's own I/O there.
- Robot programs run side by side, each on its own: started from the page
  or by the PLC, a program goes on beside those running.
- The chuck closes and opens over the machine's **척 개폐** time: **척
  물림됨** comes on once it has closed, **척 풀림됨** once it is open
  again, and a cycle starts only clamped.

Checked against servers that are not KYNEX's own, free ones, with a small
PLC program in `tools/plc/check.py` running a lathe's door and chuck over
and over: pymodbus for Modbus, asyncua for OPC UA. asyncua 1.1.8 does not
work on Python 3.14 (not even with itself), so it runs on Python 3.8 in a
virtual environment of its own:

```
pip install pymodbus
cargo run -p kynex -- view --empty --port 8097 --project target/plc/kynex-project.json
python tools/plc/check.py --cycles 3

py -3.8 -m venv target/plc/venv38
target/plc/venv38/Scripts/python -m pip install --upgrade pip
target/plc/venv38/Scripts/python -m pip install --only-binary=:all: asyncua
cargo run -p kynex -- view --empty --port 8098 --project target/plc/kynex-project-ua.json
target/plc/venv38/Scripts/python tools/plc/check.py --protocol opcua --kynex http://127.0.0.1:8098 --cycles 3
target/plc/venv38/Scripts/python tools/plc/check.py --protocol opcua --kynex http://127.0.0.1:8098 --security encrypt --user kynex --password secret
```

Over a Basic256Sha256 channel, signed and encrypted, logged in as a user,
the same program ran two cycles within 0.125 s of the lathe's times;
signed only, within 0.11 s. With the server's certificate replaced KYNEX
refused it, saying both thumbprints; with a wrong password the server's
`BadUserAccessDenied` showed in the panel.

Every step took the lathe's own time to within 0.13 s over either (3 s
doors, 1 s chuck), the rest being the 50 ms exchange and the program's
scan; also with a second lathe wired to the same nodes.

A PLC starting a robot: with a UR5e's program (MoveJ, **PLC 신호 쓰기**
준비 = 1, MoveL) and the table tying coil 10 to its start, coil 110 to it
running and coil 111 to 준비, `tools/plc/robot_check.py` on pymodbus
turned coil 10 on: the program ran 0.05 s later, set 준비 at 0.42 s, and
was done at 1.05 s.

## Machine tools (MTConnect, umati)

A machine of the cell can follow a real machine tool on the shop floor
(`apps/kynex/src/mtconnect.rs`): **실제 장비 따라가기** in a CNC machine's or
moulding machine's inspector takes the machine's MTConnect agent
(`http://host:5000`, plain HTTP as shop-floor agents serve it) and its
device's name (empty: the agent's first). KYNEX asks the agent for the
device's current state about once a second and shows it beside the box;
the machine then is the real one: its door open or shut as the real
door is (`DoorState`), cutting while it is `ACTIVE` (`Execution`) — its
own cycle not run — and its cycles the parts made since it was first
read (`PartCount`, counted again after a reset). It takes no commands
while it follows. Following is kept in the project file; it is set only
from the computer KYNEX runs on.

Checked two ways, as no reference agent ran here (Docker was off):

- The MTConnect Institute's public demo agent, live
  (`http://demo.mtconnect.org:5000`): its Mazak, cutting, followed in the
  viewer ("Mazak · ACTIVE · 문 CLOSED · 생산 0 · 101010"); its whole answer
  kept as a test's fixture (`mtconnect/demo_current.xml`), read for both
  its devices.
- `tools/mtconnect/check.py`: a small agent answering in the same form,
  its machine opening its door for 2 s, shutting it, cutting for 4 s and
  making a part, over and over; KYNEX's lathe followed each change, its
  cycles counting the parts.

The same box follows a machine over **umati**, OPC UA for Machine Tools
(OPC 40501-1, on Machinery, OPC 40001-1; `apps/kynex/src/umati.rs`): its
way set to umati, it takes the machine's OPC UA server
(`opc.tcp://host:4840/path`), the node id of the machine's own object
(`ns=3;s=Machine1`) and the server's security and user, as the PLC
connection takes them (same client, same certificate, the server's
certificate trusted on first meeting and refused if it changes, the
password never saved). KYNEX finds the machine's parts by the
specifications' browse names from that node and reads them about once a
second:

- `Monitoring/MachineTool/MachineryItemState/CurrentState`: `Executing`
  is cutting; `NotAvailable` and `OutOfService` are the machine away.
- `Production/ActiveProgram/State/CurrentState`: `Running` is cutting
  too, and each time it comes to `Ended` a part is counted.
- `Production/ActiveProgram/Name`: the program.

The specifications name no door, so a machine followed over umati keeps
its door as it is.

Checked with `tools/umati/check.py`, on asyncua (1.1.5 on Python 3.8, as
for the PLC): an OPC UA server loading the OPC Foundation's own nodesets
(DI, IA, Machinery, ISA95 Job Control, MachineTool, from
OPCFoundation/UA-Nodeset) and making one machine of `MachineToolType`,
idle, then running its program for 4 s, then the program ended, over and
over. KYNEX's lathe, set to follow it through the viewer's request, cut
while it ran and counted every ended program as a part ("ACTIVE · 생산 3
· O1234").

```
kynex view --empty --port 8101 --project target/umati/kynex-project.json
target/plc/venv38/Scripts/python tools/umati/check.py
```

## Real robots (UR RTDE)

A UR robot in the scene can follow a real one (`apps/kynex/src/rtde.rs`).
In the robot card, under **실제 로봇**, enter the robot's IP address and
press **따라가기**:

- KYNEX reads the robot over RTDE (port 30004, protocol 2) 25 times a
  second: its joints, its digital outputs and its program's state. It
  sends nothing to the robot. Any e-Series controller, and CB3 from
  PolyScope 3.4 on, answers.
- The robot in the scene stands as the real one does. The card says
  **연결됨** and whether the robot's program is running. If the link
  drops, KYNEX connects again every 2 s and shows why it could not.
- A grip point whose 그리퍼 닫기 output is wired (I/O 연결) closes and
  opens as that output of the real robot does, taking and letting go of
  parts as it would in a run.
- While a robot is followed, its program does not run in KYNEX. **멈춤**
  lets it go. Following starts from the computer running KYNEX only, and
  the address is remembered in the browser, not in the project.

Checked on URSim (UR5e, free Docker image `universalrobots/ursim_e-series`).
A `movej` sent to it was followed throughout, and KYNEX ended on the target
joints to 0.1°.

## Real AMRs (MQTT, VDA 5050)

An AMR in the scene can follow a real one through its fleet's MQTT
broker (`apps/kynex/src/mqtt.rs`). In the AMR's inspector, open **실제
장비 따라가기**, choose **MQTT (VDA 5050)**, and enter the broker
(`host` or `host:port`, 1883 by default) and the AMR's state topic:

- VDA 5050's `state` message (`uagv/v2/<manufacturer>/<serial>/state`) is
  read for `agvPosition` (x, y metres and θ radians on the map), `driving`,
  `batteryState` and `errors`. A message with `x`, `y` and `theta` (or
  `yaw`) at its top works too. The map's origin is KYNEX's world origin.
- The AMR stands where the messages say, and the parts on its top plate
  ride with it. The inspector shows the connection, driving or stopped,
  the battery, any errors, and how long ago the last position came.
- A user name and password can be given. The password is not saved in
  the project, so enter it again after reopening.
- While it follows, it is not sent to stops.

MQTT 3.1.1 at QoS 0, read only, with KYNEX's own client. Checked with the
free Mosquitto broker (Docker `eclipse-mosquitto:2`): VDA 5050 messages
published with `mosquitto_pub` moved the AMR to x 2000, y 500 mm, turned
90°, as the last message said.

## Installing KYNEX

```
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

builds `target\dist\KYNEX-<version>-setup.exe` and
`target\dist\KYNEX-<version>.msi` from a release build. Both install two
programs:

- **`kynex-studio.exe`**, what the Start menu's (and the desktop's) KYNEX
  starts: KYNEX on its own in a window of its own, the system's WebView2
  (part of Windows 10 and 11), no console and no browser. It serves the
  viewer on 8090, or the next free port up to 8099, with the project last
  opened. Closing the window ends KYNEX; the project is saved as it goes.
  WebView2's own data is kept in `%APPDATA%\kynex\webview`. If KYNEX cannot
  start (its project open in another KYNEX, say), the window says why.
- **`kynex.exe`**, the command line, as before (`kynex view`, `compare`,
  `link`, `inspect`, `bench`).

The setup.exe (Inno Setup 6, Korean or English) installs for the user alone
without administrator rights, or for all users if chosen; it adds a Start
menu entry, a desktop one if asked, and starts KYNEX at the end. The MSI
(WiX 5) installs for all users, as IT deploys it, and replaces an older
version; it shows no wizard pages, as the standard ones need a licence to
accept and KYNEX has none yet. The demo projects are inside the programs
themselves; there is nothing more to install. Removing either leaves the user's projects
(`Documents\KYNEX`) and settings (`%APPDATA%\kynex`). Both programs carry
KYNEX's icon and version (`apps/kynex/assets/kynex.rc`, built in by
`build.rs` with the Windows SDK's `rc.exe`).

The tools are free: Inno Setup (`winget install JRSoftware.InnoSetup`) and
WiX 5 (`dotnet tool install --global wix --version 5.0.2`; WiX 6 and later
come with a maintenance-fee licence). The installers are not code-signed:
Windows SmartScreen warns about an unsigned setup.exe until a code-signing
certificate signs it.

### Android

KYNEX runs on an Android phone or tablet (Android 8 and on, arm64) as the
same program the desktop runs. The app (`android/`) carries KYNEX built
for the device, starts it, and shows its viewer in a WebView from
127.0.0.1: nothing of KYNEX is written again for it.

    tools/android.sh            # → android/app/build/outputs/apk/release/app-release.apk
    tools/android.sh install    # and installed on the device or emulator connected

It needs the Android SDK with an NDK, a JDK 17 and the Rust target
(`rustup target add aarch64-linux-android`); the script says what it
misses. The APK is signed as a debug build is, to install by hand, unless
a key is given (`KYNEX_KEYSTORE`, `KYNEX_KEYSTORE_PASSWORD`,
`KYNEX_KEY_ALIAS`), as publishing asks. Projects are kept in the app's own
folder, `Android/data/kr.smic.kynex/files/projects`, where a file manager
or a computer reaches them; the AI chat's keys in the app's private
settings. KYNEX ends when the app is closed, and saves the project as it
goes. The page is the desktop's: on a phone the side panels are drawers,
and it is easier used on a tablet or turned on its side.

## Benchmark

```
cargo run --release -p kynex -- bench              # this side only
cargo run --release -p kynex -- bench --browser    # also the viewer, on this machine's GPU
```

The benchmark builds synthetic factories in four tiers: `cell` (500 parts),
`line` (5k), `factory` (20k) and `factory-xl` (50k). It measures model
rebuilds, the viewer's scene and updates, and the shared session's snapshot
and patches. With `--browser`, the viewer opens in the default browser and
reports its load time, frame rate and draw calls while it orbits the scene.
Results are written to `bench-results/`. Use `--no-open` to serve the
page without opening it, for example to drive it from another browser.

Measured on 2026-10-13 with an RTX 4060 Ti, Chromium on Direct3D 11, a
release build, 1% of parts moving 20 times a second:

| Parts | Overview fps | Close-up fps | First frame | Server update, 1 part moved |
|---|---|---|---|---|
| 500 | 129 | 130 | 0.16 s | 0.2 ms |
| 5,000 | 130 | 130 | 0.22 s | 0.8 ms |
| 20,000 | 117 | 109 | 0.67 s | 4.3 ms |
| 50,000 | 63 | 42 | 1.5 s | 11 ms |

129-130 fps is the display's refresh limit. Kreate's own collab session
does not keep up past a few thousand objects. See K6 in
docs/kreate-change-requests.md.

## Kreate dependency

Kreate is pinned to one commit (`rev` in `Cargo.toml`) and fetched with the
git CLI, because the repository is private. To change Kreate and KYNEX
together, build against the checkout beside this one:

```
cargo --config .cargo/kreate-local.toml test --workspace
```

The changes KYNEX needs from Kreate are in
[docs/kreate-change-requests.md](docs/kreate-change-requests.md).

## Layout

| Path | What |
|---|---|
| `crates/kynex-link` | `KreateLink`: the session connection, the mirrored `Document`, reconnection |
| `crates/kynex-model` | `Model`: world poses, robots as joint trees, and `Diff` between models |
| `crates/kynex-kin` | `Kinematics`: forward kinematics, Jacobian, inverse kinematics with limits and mimic joints; `path`: MoveJ/MoveL timing; `urscript`: UR post-processor |
| `crates/kynex-collide` | Mesh-to-mesh contact: exact triangle tests, a BVH per mesh, and a broad phase over the scene |
| `crates/kynex-view` | The viewer: scene → JSON (`ViewState`), HTTP/SSE server, and the web page (`web/`) |
| `apps/kynex` | The command line (`view`, `link`, `inspect`) |

The Kreate crates (`kreate-scene`, `kreate-io`, `kreate-collab`) are path
dependencies on `../Kreate`. Both sides use the same scene types, so nothing
is converted between them. `Cargo.lock` started as a copy of Kreate's.

## Tests

```
cargo test --workspace
```

`crates/kynex-link/tests/live.rs` runs a real relay and a real Kreate
`Session`. It checks that a joint turned in Kreate arrives in KYNEX within
500 ms, with the child link's world pose correct to 1e-9 m. It also checks
limit changes, adding and deleting objects, KYNEX connecting first, and a
wrong session key.
