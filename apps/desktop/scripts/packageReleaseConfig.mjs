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
  if (builderTarget !== "mac") return [];
  // The packaged sidecar cannot depend on the signing machine's Homebrew libraries.
  const features = ["vendored-git"];
  // Sessions stay in JSON files until the owner moves a workspace to SQLite. Only
  // macOS arm64 is qualified for that, and the alpha leaves it out.
  if (electronArch === "arm64" && channel !== "unsigned-alpha") features.push("sqlite-activation");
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
  if (channel !== "latest" && channel !== "nightly" && channel !== "unsigned-alpha") {
    throw new Error("release channel must be latest, nightly or unsigned-alpha");
  }
  const args = [cliPath, `--${builderTarget}`, `--${electronArch}`, "--publish", "never"];
  if (channel === "unsigned-alpha") {
    if (builderTarget !== "mac" && builderTarget !== "win") {
      throw new Error("the unsigned alpha supports only macOS and Windows");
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
