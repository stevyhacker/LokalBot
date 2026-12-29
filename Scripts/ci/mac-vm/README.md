# Mac CI in a VM on the maintainer's Mac

GitHub's Mac runners are sometimes so short that a job waits 15 minutes and is
then dropped ("The job was not acquired by Runner"). These workflows can use a
virtual machine on the maintainer's own Mac when it is available.

- **Build** runs `xcodebuild (macOS)` and `xcodebuild test (macOS)` in separate
  VMs. The test job checks the compiled products, runs the unit suite and
  exercises a synthetic workday. GitHub reports the workday result separately.
- **Companion iOS** runs `Kit tests, app build and end-to-end test`.
- **UI Tests** can compile in one VM and run XCUITest in a fresh VM. The
  test job uses the guest's own desktop. It never drives the host Mac.

Scheduled UI runs, the macOS 15 compatibility run, nightly runs and release
jobs stay on GitHub-hosted runners.

## Using it

```bash
Scripts/ci/mac-vm/mac-vm.py start     # take jobs; returns at once
Scripts/ci/mac-vm/mac-vm.py status    # what it's doing, and any job waiting for this Mac
Scripts/ci/mac-vm/mac-vm.py stop      # finish the current job, then stop
Scripts/ci/mac-vm/mac-vm.py stop --now
```

It takes a job about a minute after `start`. It stops by itself after two hours
without a job (`--idle-minutes` changes that), and it doesn't take new jobs on
battery. It keeps the Mac awake while it runs, but closing the lid still puts the
Mac to sleep and fails the job. Run `stop` before unplugging the VM's drive:
unplugging it ends the VM and fails the job it was running.

Build and UI Tests pick a runner for tests after compilation succeeds. If the VM
compiled the app, the picker checks every 15 seconds for up to 90 seconds
while the next VM starts. After a GitHub build it checks once. If no VM is
idle, the tests run on GitHub. You can stop the service during compilation
without committing the tests to a runner that will be offline.

- A job already assigned to GitHub doesn't move here. Cancel the run and use
  **Re-run all jobs** to pick again.
- A job that was sent here waits for this Mac, even after `stop`. `stop` lists
  such jobs; cancel those runs and use **Re-run all jobs**.
- There is one VM, so a second job waits for the first to finish.

`SELF_HOSTED_RUNNERS` set to `off` sends everything to GitHub, as for the
[Linux and Windows machines](../../../LinuxWindows/scripts/ci/runners/README.md).
The same `RUNNER_STATUS_TOKEN` lets the picker see whether the VM is idle.

## UI tests

The UI workflow prefers an idle VM on same-repository pull requests and
when dispatched with `Scripts/test/ui-tests.sh --remote`. In GitHub Actions,
select **Use the isolated Mac VM when idle** to opt in on a manual run.
The visual matrix is a separate option. Release preparation leaves the VM
option off. Forks, missing runner credentials and failed lookups use GitHub.

Each clone starts with a fixed 1920×1080 display. After network isolation
passes, the service checks the console user, active display and unattended
Automation Mode setting as `runner`. Only a ready desktop gets the extra
`lokalbot-mac-ui` label. An older runner can still compile. Restart the
service to pick up the new checks. The existing VM image can be reused.
No Accessibility or Automation grant is needed on the host.

The VM runs the four groups in order in one job, including the background
and Reduce Motion tests. A focused dispatch runs just the selected test.
If the VM is unavailable at selection, GitHub runs the usual parallel
groups. Test failures stay visible on either path. Both paths check the same
test inventory and, when requested, all 78 visual captures.

## Setting it up

It needs Apple silicon, 32 GB of memory or more, and about 140 GB on an APFS
drive. An external SSD is fine.

```bash
brew install openai/tools/tart gh
Scripts/ci/mac-vm/mac-vm.py setup --home "/Volumes/DRIVE/LokalBot CI VM"
```

`setup` downloads the pinned macOS and Xcode image (about 70 GB), adds the pinned
Actions runner and Rust, locks the VM down, starts a Simulator once so later
starts are quick, and saves the result as the copy every job starts from. It also
downloads the pinned [gvproxy](https://github.com/containers/gvisor-tap-vsock),
which carries the VM's traffic. Nothing needs administrator rights on the Mac. Run
`setup` again after changing `IMAGE` or `PINS` in `mac-vm.py`, a script in `guest/`,
or `LinuxWindows/rust-toolchain.toml`. The Xcode version has to match `build.yml`.

To remove it, run `stop` and delete the folder.

## What a job can and can't do

Jobs run code from the repository's branches and pull requests. The picker never
sends a pull request from a fork here, and the repository requires approval
before any outside contributor's workflow runs. Beyond that:

| | |
|---|---|
| Between jobs | Each job gets a new copy of the VM, which is deleted afterwards. Its runner is registered for one job only |
| The Mac's files | Nothing is shared: no folders, clipboard, audio or USB devices |
| Networks | The VM isn't connected to the Mac's network. A filter on the Mac passes on only its TCP and UDP traffic to public addresses, so Tailscale, the home network, the router and the Mac itself are out of reach. Names resolve through public DNS servers |
| Account | Jobs run as `runner`, which has no administrator rights. The image's default password is replaced with a random one nobody keeps |
| Secrets | Only the picker on GitHub reads the runner status token. Jobs in the VM use no repository secrets |
| GitHub's caches | Read only, because release builds restore some of the same caches |

`check-isolation.sh` tests this inside every new VM, as the account a job uses,
before the VM registers with GitHub. If anything is reachable that shouldn't be,
the VM is deleted and takes no job.

### The network filter

The VM's network card is one end of a socket on the Mac. `vm_network.py` reads every
frame the VM sends and drops everything except TCP and UDP to public IPv4
addresses. What it allows goes to gvproxy, which opens the connection as an ordinary
program, in a sandbox that keeps it away from the Mac's files and local services.
Nothing in the VM can change this, even a job that takes the VM over completely.

The filter also blocks the network's own public address, which it looks up when a VM
starts and every five minutes after that. Home routers often answer on that address
from inside the house, admin page included.

A second packet filter inside the VM blocks the same private networks. `setup` turns
it off and runs `check-isolation.sh` again, so the filter on the Mac is proven on its
own.
