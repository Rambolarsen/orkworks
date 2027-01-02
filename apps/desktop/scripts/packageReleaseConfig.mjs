export function createReleaseBuildPlan(platform, arch) {
  switch (platform) {
    case "darwin":
      if (arch === "x64") {
        return [
          {
            builderTarget: "mac",
            electronArch: "x64",
            rustTarget: "x86_64-apple-darwin",
            sidecarBinaryName: "orkworksd",
          },
        ];
      }
      if (arch === "arm64") {
        return [
          {
            builderTarget: "mac",
            electronArch: "arm64",
            rustTarget: "aarch64-apple-darwin",
            sidecarBinaryName: "orkworksd",
          },
        ];
      }
      break;
    case "win32":
      return [
        {
          builderTarget: "win",
          electronArch: "x64",
          rustTarget: "x86_64-pc-windows-msvc",
          sidecarBinaryName: "orkworksd.exe",
        },
      ];
    case "linux":
      return [
        {
          builderTarget: "linux",
          electronArch: "x64",
          rustTarget: "x86_64-unknown-linux-gnu",
          sidecarBinaryName: "orkworksd",
        },
      ];
  }

  throw new Error(`Unsupported release platform/arch: ${platform}/${arch}`);
}

/** Cargo features of the packaged sidecar. */
export function sidecarFeatures({ builderTarget, electronArch }, channel) {
  const features = [];
  // The packaged sidecar cannot depend on the signing machine's Homebrew libraries.
  if (builderTarget === "mac") features.push("vendored-git");
  // Lets the owner move a workspace to SQLite. Among releases, only signed macOS arm64
  // ones have it. The personal build has it on every platform it supports.
  const signedMac = builderTarget === "mac" && electronArch === "arm64" && channel !== "unsigned-alpha";
  if (channel === "personal" || signedMac) features.push("sqlite-activation");
  return features;
}

export function electronBuilderInvocation(
  nodeExecutable,
  cliPath,
  { builderTarget, electronArch },
  {
    channel = "latest",
    buildVersion,
    macBundleVersion,
  } = {},
) {
  if (!["latest", "nightly", "unsigned-alpha", "personal"].includes(channel)) {
    throw new Error("release channel must be latest, nightly, unsigned-alpha or personal");
  }
  const args = [cliPath, `--${builderTarget}`, `--${electronArch}`, "--publish", "never"];
  if (channel === "unsigned-alpha" || channel === "personal") {
    if (builderTarget !== "mac" && builderTarget !== "win") {
      throw new Error("unsigned builds support only macOS and Windows");
    }
    // Lists merge across extended configs, so name the only macOS target here.
    if (builderTarget === "mac") args.splice(2, 0, "dmg");
    args.push("--config", "electron-builder.alpha.yml");
  }
  if (channel === "nightly") {
    if (typeof buildVersion !== "string" || buildVersion.length === 0) {
      throw new Error("nightly build version is required");
    }
    if (builderTarget === "mac" && (typeof macBundleVersion !== "string" || macBundleVersion.length === 0)) {
      throw new Error("nightly macOS bundle version is required");
    }
    args.push(
      "--config.publish.channel=nightly",
      `--config.${builderTarget}.publish.channel=nightly`,
      "--config.generateUpdatesFilesForAllChannels=false",
      `--config.buildVersion=${buildVersion}`,
    );
    if (builderTarget === "mac") {
      args.push(`--config.mac.bundleVersion=${macBundleVersion}`);
    }
  }
  return {
    command: nodeExecutable,
    args,
  };
}
