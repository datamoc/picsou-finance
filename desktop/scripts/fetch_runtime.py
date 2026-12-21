"""Assembles desktop/runtime from the Docker release, for `cargo tauri build` to bundle.

  runtime/jre/        Temurin JRE, the Java major of backend/pom.xml (Adoptium API)
  runtime/postgres/   PostgreSQL binaries, the Compose major (zonky embedded-postgres)
  runtime/app.jar     backend/target/*.jar   (build it first: make desktop does)
  runtime/spa/        frontend/dist
  runtime/python/     CPython of the base Dockerfile's minor (python-build-standalone) with the
                      shared sidecar pins (services/base/requirements.txt) installed
  runtime/sidecars/   lib/ (the shared sidecar packages), one folder per desktop sidecar holding
                      the files its Dockerfile COPYs, and sidecars.json (the names, for the shell)

Versions come from `.github/scripts/sidecars.py --desktop`, so the desktop app follows the
Docker release. Every download is checked against its published SHA-256. Linux and Windows,
x86_64 only; macOS comes with #591. The platform is the one this script runs on.
"""

import hashlib
import io
import json
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import xml.etree.ElementTree as ElementTree
import zipfile

ROOT = Path(__file__).resolve().parents[2]
RUNTIME = ROOT / "desktop/runtime"
WINDOWS = sys.platform == "win32"
OS = "windows" if WINDOWS else "linux"
ADOPTIUM = "https://api.adoptium.net/v3/assets/latest/{java}/hotspot?os=" + OS + "&architecture=x64&image_type=jre"
ZONKY_ARTIFACT = f"embedded-postgres-binaries-{OS}-amd64"
ZONKY = f"https://repo1.maven.org/maven2/io/zonky/test/postgres/{ZONKY_ARTIFACT}"


def pins():
    out = subprocess.run([sys.executable, str(ROOT / ".github/scripts/sidecars.py"), "--desktop"],
                         capture_output=True, text=True, check=True).stdout
    return json.loads(out)


def _open(url, timeout):
    # Some mirrors refuse Python's default User-Agent with a 403.
    return urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "picsou-desktop-build"}), timeout=timeout)


def download(url, sha256):
    with _open(url, 120) as response:
        body = response.read()
    if hashlib.sha256(body).hexdigest() != sha256.strip().split()[0]:
        sys.exit(f"checksum mismatch for {url}")
    return body


def text(url):
    with _open(url, 60) as response:
        return response.read().decode()


def latest_postgres(major):
    """The newest zonky release of the Compose major, e.g. 16.9.0."""
    metadata = ElementTree.fromstring(text(f"{ZONKY}/maven-metadata.xml"))
    versions = [v.text for v in metadata.iter("version")
                if v.text and re.fullmatch(r"\d+(\.\d+)*", v.text) and v.text.split(".")[0] == major]
    if not versions:
        sys.exit(f"no zonky PostgreSQL {major} release")
    return max(versions, key=lambda v: tuple(int(part) for part in v.split(".")))


def extract(archive, target, strip_top=False):
    shutil.rmtree(target, ignore_errors=True)
    target.mkdir(parents=True)
    if archive[:2] == b"PK":  # the Windows JRE is a zip, the rest are tar archives
        with zipfile.ZipFile(io.BytesIO(archive)) as bundle:
            for name in bundle.namelist():
                parts = Path(name).parts[1:] if strip_top else Path(name).parts
                if not parts or name.endswith("/"):
                    continue
                destination = target.joinpath(*parts)
                if not destination.resolve().is_relative_to(target.resolve()):
                    sys.exit(f"unsafe path in archive: {name}")
                destination.parent.mkdir(parents=True, exist_ok=True)
                destination.write_bytes(bundle.read(name))
        return
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        for member in tar.getmembers():
            if strip_top:
                parts = Path(member.name).parts[1:]
                if not parts:
                    continue
                member.name = str(Path(*parts))
            tar.extract(member, target, filter="data")


PBS = "https://api.github.com/repos/astral-sh/python-build-standalone/releases/latest"
PBS_TRIPLE = "x86_64-pc-windows-msvc" if WINDOWS else "x86_64-unknown-linux-gnu"
PYTHON_EXE = "python.exe" if WINDOWS else "bin/python3"


def python_runtime(minor):
    """A relocatable CPython of the Docker base's minor, checked against the release's SHA256SUMS,
    with the pins every sidecar shares installed into it."""
    release = json.loads(text(PBS))
    pattern = re.compile(rf"cpython-({re.escape(minor)}\.\d+)\+\d+-{PBS_TRIPLE}-install_only\.tar\.gz")
    found = [(tuple(map(int, match.group(1).split("."))), asset) for asset in release["assets"]
             if (match := pattern.fullmatch(asset["name"]))]
    if not found:
        sys.exit(f"no python-build-standalone {minor} build for {PBS_TRIPLE} in {release['tag_name']}")
    asset = max(found, key=lambda item: item[0])[1]
    sums = next(a for a in release["assets"] if a["name"] == "SHA256SUMS")
    digest = next((line.split()[0] for line in text(sums["browser_download_url"]).splitlines()
                   if line.split()[-1:] == [asset["name"]]), None)
    if not digest:
        sys.exit(f"{asset['name']} is not in SHA256SUMS")
    extract(download(asset["browser_download_url"], digest), RUNTIME / "python", strip_top=True)
    for unused in ("Lib/test", "Lib/idlelib", "tcl"):  # tests and Tk: no sidecar uses them
        shutil.rmtree(RUNTIME / "python" / unused, ignore_errors=True)
    subprocess.run([str(RUNTIME / "python" / PYTHON_EXE), "-m", "pip", "install", "--no-cache-dir",
                    "--disable-pip-version-check", "--no-warn-script-location",
                    "-r", str(ROOT / "services/base/requirements.txt")], check=True)
    return asset["name"]


def sidecars(manifest):
    """The shared packages and, per desktop sidecar, exactly the files its Dockerfile COPYs."""
    root = RUNTIME / "sidecars"
    shutil.rmtree(root, ignore_errors=True)
    skip = shutil.ignore_patterns("__pycache__", "test_*", "testing.py")
    for package in ("picsou_sidecar", "euro_information", "bpce"):
        shutil.copytree(ROOT / "services/base" / package, root / "lib" / package, ignore=skip)
    names = []
    for sidecar in manifest["sidecars"]:
        if not sidecar["desktop"]:
            continue
        folder = ROOT / "services" / sidecar["service"]
        dockerfile = (folder / "Dockerfile").read_text(encoding="utf-8")
        copied = [name for line in re.findall(r"(?m)^COPY (.*?) \./$", dockerfile)
                  if not line.startswith("--") for name in line.split()]
        if "main.py" not in copied:
            sys.exit(f"{sidecar['service']}: its Dockerfile does not COPY main.py")
        (root / sidecar["service"]).mkdir()
        for name in copied:
            shutil.copy2(folder / name, root / sidecar["service"] / name)
        names.append(sidecar["service"])
    (root / "sidecars.json").write_text(json.dumps(names), encoding="utf-8")
    return names


def main():
    manifest = pins()
    if not (ROOT / "frontend/dist/index.html").exists() or not list((ROOT / "backend/target").glob("*.jar")):
        sys.exit("build the backend jar and frontend/dist first (make desktop)")

    jre = json.loads(text(ADOPTIUM.format(java=manifest["java"])))[0]["binary"]["package"]
    extract(download(jre["link"], jre["checksum"]), RUNTIME / "jre", strip_top=True)

    version = latest_postgres(manifest["postgres"])
    jar_url = f"{ZONKY}/{version}/{ZONKY_ARTIFACT}-{version}.jar"
    jar = zipfile.ZipFile(io.BytesIO(download(jar_url, text(f"{jar_url}.sha256"))))
    archive = next(name for name in jar.namelist() if name.endswith(".txz"))
    extract(jar.read(archive), RUNTIME / "postgres")

    for tool in ("postgres", "initdb", "pg_ctl"):
        if not (RUNTIME / "postgres/bin" / f"{tool}{'.exe' if WINDOWS else ''}").exists():
            sys.exit(f"the PostgreSQL bundle has no {tool}")
    python = python_runtime(manifest["python"])
    native = sidecars(manifest)
    shutil.copy2(next((ROOT / "backend/target").glob("picsou-backend-*.jar")), RUNTIME / "app.jar")
    shutil.rmtree(RUNTIME / "spa", ignore_errors=True)
    shutil.copytree(ROOT / "frontend/dist", RUNTIME / "spa")
    print(f"runtime ready: JRE {jre['name']}, PostgreSQL {version}, {python}, sidecars {', '.join(native)}")


if __name__ == "__main__":
    main()
