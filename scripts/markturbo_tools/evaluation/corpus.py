"""The approved Goal 01 manifest, scoring registry, and content-free corpus identity."""

from __future__ import annotations

import hashlib
import re
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path, PurePosixPath


REPO = Path(__file__).resolve().parents[3]
CORPUS_VERSION = "goal-01-v1"
CORPUS_RELATIVE = Path("evaluation") / "goal-01"
MANIFEST_RELATIVE = CORPUS_RELATIVE / "MANIFEST.sha256"
MANIFEST_SCHEMA = "markturbo-goal-06-manifest-v1"
# Owner-approved digest for the immutable goal-01-v1 manifest bytes.
APPROVED_MANIFEST_SHA256 = "290a0421753974dabb0cef1552f158cba4ddf2cafd3d91f0ea256d406f561f7c"
EXPECTED_ARTIFACT_COUNT = 12
EXPECTED_SCORING_ITEM_COUNT = 60
SHA256_PATTERN = re.compile(r"[0-9a-f]{64}")
_CORPUS_VERSION_HEADER = "# corpus-version: goal-01-v1"
_MANIFEST_FORMAT_HEADER = "# format: sha256  repository-relative-path"
_MANIFEST_ENTRY_PATTERN = re.compile(r"([0-9a-f]{64})  ([^\r\n]+)")
_ARTIFACT_ROW_PATTERN = re.compile(r"^(TP|SP|AI|AS)-[0-9]{2}$")
_SCORING_SECTION_PATTERN = re.compile(r"^### ((?:TP|SP|AI|AS)-[0-9]{2}) - .+$")
_SCORING_ITEM_PATTERN = re.compile(r"^\| `((?:TP|SP|AI|AS)-[0-9]{2}-HI-[0-9]{2})` \| .+ \|$")


class EvaluationError(ValueError):
    """A checked-in corpus or owner-local evidence input is invalid."""


@dataclass(frozen=True)
class ManifestEntry:
    path: str
    sha256: str
    byte_count: int


@dataclass(frozen=True)
class ArtifactMetadata:
    artifact_id: str
    lens: str
    path: str
    file_count: int
    byte_count: int
    sha256: str
    files: tuple[ManifestEntry, ...]

    def evidence(self) -> dict[str, object]:
        return {
            "artifact_id": self.artifact_id,
            "lens": self.lens,
            "path": self.path,
            "file_count": self.file_count,
            "byte_count": self.byte_count,
            "sha256": self.sha256,
            "files": [
                {
                    "path": item.path,
                    "byte_count": item.byte_count,
                    "sha256": item.sha256,
                }
                for item in self.files
            ],
        }


@dataclass(frozen=True)
class ManifestVerification:
    root: Path
    corpus_version: str
    manifest_sha256: str
    entries: tuple[ManifestEntry, ...]
    artifacts: tuple[ArtifactMetadata, ...]
    scoring_item_ids: tuple[tuple[str, tuple[str, ...]], ...]

    def evidence(self) -> dict[str, object]:
        return {
            "schema": MANIFEST_SCHEMA,
            "corpus_version": self.corpus_version,
            "manifest_sha256": self.manifest_sha256,
            "manifest_entry_count": len(self.entries),
            "artifact_count": len(self.artifacts),
            "artifacts": [artifact.evidence() for artifact in self.artifacts],
        }

    def item_ids_for(self, artifact_id: str) -> frozenset[str]:
        for scored_artifact_id, item_ids in self.scoring_item_ids:
            if scored_artifact_id == artifact_id:
                return frozenset(item_ids)
        raise EvaluationError("scoring registry does not define the artifact")


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _safe_relative_path(value: object, *, field: str) -> str:
    if not isinstance(value, str) or not value or "\\" in value:
        raise EvaluationError(f"{field} must be a normalized repository-relative path")
    path = PurePosixPath(value)
    if path.is_absolute() or ".." in path.parts or "." in path.parts:
        raise EvaluationError(f"{field} must be a normalized repository-relative path")
    normalized = path.as_posix()
    if normalized != value:
        raise EvaluationError(f"{field} must be a normalized repository-relative path")
    return value


def _read_bytes(path: Path, *, label: str) -> bytes:
    try:
        return path.read_bytes()
    except OSError as error:
        raise EvaluationError(f"could not read {label}") from error


def _parse_manifest(manifest_bytes: bytes) -> tuple[str, list[ManifestEntry]]:
    try:
        text = manifest_bytes.decode("utf-8")
    except UnicodeDecodeError as error:
        raise EvaluationError("manifest is not valid UTF-8") from error

    lines = text.splitlines()
    if len(lines) < 3 or lines[0] != _CORPUS_VERSION_HEADER or lines[1] != _MANIFEST_FORMAT_HEADER:
        raise EvaluationError("manifest headers do not match the approved corpus")

    entries: list[ManifestEntry] = []
    seen: set[str] = set()
    for line in lines[2:]:
        if not line:
            continue
        match = _MANIFEST_ENTRY_PATTERN.fullmatch(line)
        if match is None:
            raise EvaluationError("manifest contains an invalid entry")
        digest, path = match.groups()
        path = _safe_relative_path(path, field="manifest path")
        if path in seen:
            raise EvaluationError("manifest contains a duplicate path")
        seen.add(path)
        entries.append(ManifestEntry(path=path, sha256=digest, byte_count=-1))
    if not entries:
        raise EvaluationError("manifest contains no entries")
    return CORPUS_VERSION, entries


def _artifact_rows(corpus_bytes: bytes) -> list[tuple[str, str, str]]:
    try:
        text = corpus_bytes.decode("utf-8")
    except UnicodeDecodeError as error:
        raise EvaluationError("CORPUS.md is not valid UTF-8") from error

    rows: list[tuple[str, str, str]] = []
    for line in text.splitlines():
        if not line.startswith("|"):
            continue
        columns = [column.strip() for column in line.strip().strip("|").split("|")]
        if len(columns) < 3 or _ARTIFACT_ROW_PATTERN.fullmatch(columns[0]) is None:
            continue
        artifact_id, lens, path = columns[:3]
        path = path.strip("`")
        corpus_relative_path = path.rstrip("/")
        _safe_relative_path(corpus_relative_path, field="corpus artifact path")
        path = f"{CORPUS_RELATIVE.as_posix()}/{corpus_relative_path}"
        if any(existing[0] == artifact_id for existing in rows):
            raise EvaluationError("CORPUS.md contains a duplicate artifact id")
        rows.append((artifact_id, lens, path))
    if len(rows) != EXPECTED_ARTIFACT_COUNT:
        raise EvaluationError("CORPUS.md does not define exactly 12 evaluation artifacts")
    return rows


def _parse_scoring_registry(
    scoring_bytes: bytes,
    *,
    artifact_ids: Sequence[str],
) -> tuple[tuple[str, tuple[str, ...]], ...]:
    """Read the immutable scoring registry into artifact-bound item identifiers."""

    try:
        text = scoring_bytes.decode("utf-8")
    except UnicodeDecodeError as error:
        raise EvaluationError("SCORING.md is not valid UTF-8") from error

    expected_artifact_ids = set(artifact_ids)
    items_by_artifact: dict[str, list[str]] = {}
    current_artifact_id: str | None = None
    for line in text.splitlines():
        section_match = _SCORING_SECTION_PATTERN.fullmatch(line)
        if section_match is not None:
            current_artifact_id = section_match.group(1)
            if current_artifact_id not in expected_artifact_ids:
                raise EvaluationError("SCORING.md defines an unknown artifact")
            if current_artifact_id in items_by_artifact:
                raise EvaluationError("SCORING.md defines an artifact more than once")
            items_by_artifact[current_artifact_id] = []
            continue

        item_match = _SCORING_ITEM_PATTERN.fullmatch(line)
        if item_match is None:
            continue
        if current_artifact_id is None:
            raise EvaluationError("SCORING.md item is not assigned to an artifact")
        item_id = item_match.group(1)
        if not item_id.startswith(f"{current_artifact_id}-HI-"):
            raise EvaluationError("SCORING.md item does not belong to its artifact")
        items_by_artifact[current_artifact_id].append(item_id)

    if set(items_by_artifact) != expected_artifact_ids:
        raise EvaluationError("SCORING.md does not define every corpus artifact")
    item_ids = [item_id for items in items_by_artifact.values() for item_id in items]
    if len(item_ids) != EXPECTED_SCORING_ITEM_COUNT or len(set(item_ids)) != EXPECTED_SCORING_ITEM_COUNT:
        raise EvaluationError("SCORING.md does not define exactly 60 unique items")
    if any(items != sorted(items) for items in items_by_artifact.values()):
        raise EvaluationError("SCORING.md item identifiers must be sorted")
    return tuple((artifact_id, tuple(items_by_artifact[artifact_id])) for artifact_id in artifact_ids)


def is_within(path: Path, parent: Path) -> bool:
    try:
        path.resolve().relative_to(parent.resolve())
    except ValueError:
        return False
    return True


def _directory_digest(files: Sequence[ManifestEntry]) -> str:
    digest = hashlib.sha256()
    for item in files:
        path_bytes = item.path.encode("utf-8")
        digest.update(len(path_bytes).to_bytes(8, "big"))
        digest.update(path_bytes)
        digest.update(item.byte_count.to_bytes(8, "big"))
        digest.update(bytes.fromhex(item.sha256))
    return digest.hexdigest()


def verify_manifest(root: Path = REPO, manifest_path: Path | None = None) -> ManifestVerification:
    """Verify the approved corpus manifest and return content-free metadata."""

    root = root.resolve()
    manifest_path = (root / MANIFEST_RELATIVE) if manifest_path is None else manifest_path
    manifest_path = manifest_path.resolve()
    corpus_root = (root / CORPUS_RELATIVE).resolve()
    if not is_within(manifest_path, corpus_root) or manifest_path.name != "MANIFEST.sha256":
        raise EvaluationError("manifest path must be evaluation/goal-01/MANIFEST.sha256")
    if not corpus_root.is_dir() or manifest_path.is_symlink():
        raise EvaluationError("approved evaluation corpus is unavailable")

    manifest_bytes = _read_bytes(manifest_path, label="manifest")
    manifest_sha256 = _sha256(manifest_bytes)
    if manifest_sha256 != APPROVED_MANIFEST_SHA256:
        raise EvaluationError("manifest digest does not match the approved immutable trust anchor")
    corpus_version, parsed_entries = _parse_manifest(manifest_bytes)
    if corpus_version != CORPUS_VERSION:
        raise EvaluationError("manifest corpus version is not goal-01-v1")

    expected_paths = {entry.path for entry in parsed_entries}
    actual_paths: set[str] = set()
    for candidate in corpus_root.rglob("*"):
        if candidate.is_symlink():
            raise EvaluationError("evaluation corpus must not contain symbolic links")
        if candidate.is_file():
            relative = candidate.relative_to(root).as_posix()
            if relative != MANIFEST_RELATIVE.as_posix():
                actual_paths.add(relative)
    if actual_paths != expected_paths:
        raise EvaluationError("manifest coverage does not match regular files in the corpus")

    entries: list[ManifestEntry] = []
    for parsed in parsed_entries:
        candidate = (root / Path(*PurePosixPath(parsed.path).parts)).resolve()
        if not is_within(candidate, corpus_root) or not candidate.is_file() or candidate.is_symlink():
            raise EvaluationError("manifest references an unavailable corpus file")
        data = _read_bytes(candidate, label="corpus file")
        digest = _sha256(data)
        if digest != parsed.sha256:
            raise EvaluationError("corpus manifest hash mismatch")
        entries.append(ManifestEntry(path=parsed.path, sha256=digest, byte_count=len(data)))

    entry_by_path = {entry.path: entry for entry in entries}
    rows = _artifact_rows(_read_bytes(corpus_root / "CORPUS.md", label="CORPUS.md"))
    artifacts: list[ArtifactMetadata] = []
    for artifact_id, lens, artifact_path in rows:
        root_path = artifact_path.rstrip("/")
        candidate = (root / Path(*PurePosixPath(root_path).parts)).resolve()
        if not is_within(candidate, corpus_root):
            raise EvaluationError("artifact path escapes the approved corpus")
        prefix = root_path + "/"
        if candidate.is_file():
            selected = [entry_by_path[root_path]] if root_path in entry_by_path else []
        elif candidate.is_dir():
            selected = [entry for path, entry in entry_by_path.items() if path.startswith(prefix)]
        else:
            raise EvaluationError("CORPUS.md references an unavailable artifact")
        selected.sort(key=lambda item: item.path)
        if not selected:
            raise EvaluationError("CORPUS.md references an empty artifact")
        artifacts.append(
            ArtifactMetadata(
                artifact_id=artifact_id,
                lens=lens,
                path=root_path,
                file_count=len(selected),
                byte_count=sum(item.byte_count for item in selected),
                sha256=_directory_digest(selected),
                files=tuple(selected),
            )
        )

    if len(artifacts) != EXPECTED_ARTIFACT_COUNT:
        raise EvaluationError("verified artifact count is not 12")
    scoring_path = f"{CORPUS_RELATIVE.as_posix()}/SCORING.md"
    scoring_entry = entry_by_path.get(scoring_path)
    if scoring_entry is None:
        raise EvaluationError("manifest does not cover SCORING.md")
    scoring_item_ids = _parse_scoring_registry(
        _read_bytes(root / Path(*PurePosixPath(scoring_entry.path).parts), label="SCORING.md"),
        artifact_ids=[artifact.artifact_id for artifact in artifacts],
    )
    return ManifestVerification(
        root=root,
        corpus_version=corpus_version,
        manifest_sha256=manifest_sha256,
        entries=tuple(entries),
        artifacts=tuple(artifacts),
        scoring_item_ids=scoring_item_ids,
    )
