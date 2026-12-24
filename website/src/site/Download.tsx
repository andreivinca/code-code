import { useEffect, useState } from "react";
import { ArrowDownToLine, ArrowUpRight } from "lucide-react";
import { repo } from "./guides";
const builds: Record<string, [string, string]> = {
  "x86_64-windows.msi": ["Windows", "x64 installer"],
  "x86_64-windows.zip": ["Windows", "x64 portable"],
  "aarch64-windows.zip": ["Windows", "ARM64 portable"],
  "x86_64-linux.tar.gz": ["Linux", "x64 archive"],
  "aarch64-macos.tar.gz": ["macOS", "Apple silicon"],
  "aarch64-android.apk": ["Android", "ARM64 companion"],
};
const fallback = {
  tag: "v0.0.30",
  files: Object.keys(builds),
};
export function DownloadPage() {
  const [{ tag, files }, setRelease] = useState(fallback);
  useEffect(() => {
    const controller = new AbortController();
    fetch(
      "https://api.github.com/repos/andreivinca/code-code/releases/latest",
      { signal: controller.signal },
    )
      .then((r) => r.json())
      .then(({ tag_name: tag, assets }) => {
        if (!Array.isArray(assets) || !/^v[\d.]+$/.test(tag)) return;
        const files = Object.keys(builds).filter((f) =>
          assets.some((a) => a.name === "code-code-" + tag + "-" + f),
        );
        if (files.length) setRelease({ tag, files });
      })
      .catch(() => {});
    return () => controller.abort();
  }, []);
  return (
    <>
      <h2>Release {tag}</h2>
      {files.map((file) => (
        <a
          className="build"
          key={file}
          href={
            repo +
            "/releases/download/" +
            tag +
            "/code-code-" +
            tag +
            "-" +
            file
          }
        >
          <strong>{builds[file][0]}</strong>
          <span>{builds[file][1]}</span>
          <ArrowDownToLine />
        </a>
      ))}
      <p>
        Missing a build for your platform? Check the assets on{" "}
        <a href={repo + "/releases"}>
          all releases <ArrowUpRight />
        </a>{" "}
        for another version.
      </p>
      <h2>Install on desktop</h2>
      <h3>Windows</h3>
      <p>
        Choose the MSI for a per-user installation with optional shortcuts and
        PATH integration. For a portable ZIP, extract the entire folder and run{" "}
        <code>code-code.exe</code>, or <code>code-code tui</code> in Windows
        Terminal. Choose ARM64 only for Windows on Arm.
      </p>
      <h3>Linux & macOS</h3>
      <p>
        Unpack the archive, keep the executables together and launch{" "}
        <code>./code-code</code> from the extracted directory. Linux requires a
        Vulkan driver and a Wayland or X11 session.
      </p>
      <h3>Android</h3>
      <p>
        The APK is a companion for a desktop workspace. You’ll need an
        accessible host running code-code and an SSH connection. Install the APK
        on an ARM64 Android device.
      </p>
      <h2>Before you start</h2>
      <p>
        Install Git and the SDK for the language you use. Keep{" "}
        <code>agent-chat-host</code> beside the desktop executable for coding
        agent support.
      </p>
      <a href="#quickstart" className="primary">
        Open the quick start →
      </a>
      <h2>Updates & source</h2>
      <p>
        Click the update notice in the desktop status bar to see a new release.
        With the Windows installer, choose Restart to update after downloading.
        The <a href={repo + "#build"}>build instructions</a> cover compiling the
        IDE from source.
      </p>
    </>
  );
}
