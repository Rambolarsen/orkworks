---
type: User Guide
title: Try Freehand in an offline workspace
description: Build and run the experimental Freehand fixture through OrkWorks on Apple Silicon.
tags: [orkworks, user, freehand]
---

# Try Freehand in an offline workspace

The experimental starter kit in OrkWorks source lets you try Microsoft
Freehand as a custom coding tool on Apple Silicon. It uses a synthetic Git
repository and a local fixture provider. The fixture makes one predefined
edit and needs no account or OpenAI model requests.

## Build the guest

Use an Apple Silicon Mac with the Xcode Command Line Tools, Podman, and
an OrkWorks desktop app built from source. Start the existing
`podman-machine-default` machine in rootless mode. The build downloads
the pinned Freehand commit, base images and locked Python dependencies.

From the OrkWorks source checkout, copy the kit to a directory you control.
Use a fresh destination for the copy.

```sh
kit="$HOME/freehand-offline"
cp -R scripts/freehand-offline "$kit"
"$kit/launch.py" --build
"$kit/launch.py" --check
"$kit/launch.py" --verify-fixture
```

The last command checks the pinned provider and shell tool in the offline
guest. When it succeeds, it reports the exact single-file Git diff and zero
OpenAI requests. The kit records the image ID in `image.iid`. Launch requires
that ID in the same rootless machine and uses the cached image.

## Launch from OrkWorks

Quit OrkWorks if it is open. Open your local source build with a
temporary profile and home. Replace the example app path with the path to
your locally built OrkWorks app.

```sh
pilot_profile="$(mktemp -d)"
mkdir "$pilot_profile/home" "$pilot_profile/workspace"
HOME="$pilot_profile/home" TMPDIR="$pilot_profile" PEON_ENABLED=false \
  "/absolute/path/to/OrkWorks.app/Contents/MacOS/OrkWorks" \
  "--user-data-dir=$pilot_profile/electron" --disable-background-networking
```

1. Open the empty `workspace` directory under the temporary profile.
2. In **Settings → Coding tools**, choose **Add custom coding tool**. Paste
   the contents of `custom-tool.json` from the kit. Replace the example
   command with the kit's absolute `launch.py` path.
3. Choose **Save configuration**, enable **Freehand (offline fixture)**, and
   save the active tools. Start a new session with that tool and select
   `gpt-5.2`. The model name is a fixture label.
4. Enter the following prompt in Freehand.

   ```text
   Change message.txt from draft to approved. Leave the rest of the fixture alone.
   ```

The terminal prints `OW-PILOT exact single-file Git diff verified`, followed by
`Freehand applied the fixture edit.` The guest keeps that edit in its temporary
repository. The fixture provider issues one permitted shell command per
launch. Each session has a three-minute limit.

## Preview the fixture patch in Changes

Build and check the kit as described above. Prepare a fresh checkout from a
standalone Terminal. Keep this terminal open for the preview request.

```sh
fixture_workspace="$("$kit/launch.py" --prepare-preview)"
printf '%s\n' "$fixture_workspace"
```

1. In the disposable OrkWorks profile, choose **Open workspace…** under
   **Getting Started**, or **Open other folder…** if you’ve opened a workspace before.
   Press **Command-Shift-G** in the folder picker, paste the printed checkout
   path, and press **Return**. Select the `workspace` folder and choose **Open**.
2. Set the custom tool's launch arguments to
   `["--preview-session", "--model", "{model}"]`. Use the same launcher and
   model label as above. Leave the composer prompt blank. Start the session,
   then enter the fixture prompt above in the Freehand terminal.
3. Wait for `Fixture test passed` in the session terminal. While that
   session is open, request the preview in the standalone Terminal.

   ```sh
   (cd "$fixture_workspace" && "$kit/launch.py" --show-preview)
   ```

4. With the same session selected, open **Changes** and choose **Uncommitted changes**.
   Select `message.txt` to review the change from `draft` to `approved`.
5. Choose **Close** and verify that the container is gone using the check
   below. The disposable checkout retains the unstaged patch for review.

If you request the preview before the fixture passes, wait for the test
message and try again while the same session is open. If the session closes
or you change the prepared checkout, create a fresh preview checkout for
the next run. If the import stops during publication, inspect the
disposable checkout in **Changes** and use a fresh checkout for another run.

## Close and remove the fixture

Choose **Close** from the session's actions menu. The startup line names the
Podman container. In a separate terminal, use that exact name to see whether
it still exists.

```sh
podman --connection podman-machine-default container exists CONTAINER_NAME
echo "$?"
```

After **Close**, exit status `1` confirms the container is gone. Status `0`
means it still exists. OrkWorks keeps the closed session in the temporary
profile. Quit the disposable app and discard its temporary profile directory
to remove the setup. For a preview run, discard the kit-created checkout's
temporary parent directory when you are done reviewing the patch. To remove
the image as well, run the following before discarding the kit directory.

```sh
podman --connection podman-machine-default image rm "$(cat "$kit/image.iid")"
```
