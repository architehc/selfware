package com.selfware

import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.actionSystem.CommonDataKeys
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.ToolWindow
import com.intellij.openapi.wm.ToolWindowFactory
import com.intellij.openapi.wm.ToolWindowManager
import com.intellij.ui.content.ContentFactory
import com.intellij.ui.jcef.JBCefBrowser
import java.io.IOException
import java.nio.charset.StandardCharsets
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.InvalidPathException
import java.nio.file.LinkOption
import java.nio.file.Path
import java.nio.file.Paths
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.SecureRandom

/**
 * Selfware Code Map -- JetBrains tool window scaffold.
 *
 * Creates an embedded JCEF (Chromium) panel that renders the code graph
 * using the same HTML/Canvas visualisation shared across editors.
 * Communication between Kotlin and the webview happens via a JS bridge.
 */
class CodeMapToolWindowFactory : ToolWindowFactory, DumbAware {

    override fun createToolWindowContent(project: Project, toolWindow: ToolWindow) {
        val panel = CodeMapPanel(project)
        val content = ContentFactory.getInstance().createContent(panel.browser.component, "Code Map", false)
        toolWindow.contentManager.addContent(content)
    }
}

/**
 * Wraps a JCEF browser that loads codegraph.json and renders it safely.
 */
class CodeMapPanel(private val project: Project) {

    val browser: JBCefBrowser = JBCefBrowser()

    init {
        loadGraph()
    }

    private fun renderEmptyOrError(messageHtml: String) {
        browser.loadHTML(
            """
            <!DOCTYPE html>
            <html>
            <head>
                <meta charset="utf-8">
                <meta http-equiv="Content-Security-Policy" content="default-src 'none';">
            </head>
            <body><p>$messageHtml</p></body>
            </html>
            """.trimIndent()
        )
    }

    private fun loadGraph() {
        val basePath = project.basePath ?: return
        val configuredBinary = System.getProperty("selfware.binaryPath")
        if (!configuredBinary.isNullOrBlank() && resolveTrustedExternalBinaryPath(basePath, configuredBinary) == null) {
            renderEmptyOrError(
                "Refusing untrusted selfware.binaryPath: binary must be an absolute regular file outside the opened workspace."
            )
            return
        }
        val graphPath = listOf(
            Paths.get(basePath, "codegraph.json").toString(),
            Paths.get(basePath, ".selfware", "codegraph.json").toString(),
        ).firstNotNullOfOrNull { candidate ->
            resolveContainedWorkspacePath(basePath, candidate)?.takeIf {
                Files.isRegularFile(it, LinkOption.NOFOLLOW_LINKS)
            }
        }

        if (graphPath == null) {
            renderEmptyOrError(
                "codegraph.json not found (or refused outside workspace bounds). " +
                    "Run <code>selfware graph . --json &gt; codegraph.json</code> first."
            )
            return
        }

        val rawGraphJson = try {
            val fileSize = Files.size(graphPath)
            if (fileSize > MAX_CODEGRAPH_BYTES) {
                renderEmptyOrError("codegraph.json exceeds the 32 MiB safety limit and was not loaded.")
                return
            }
            Files.newInputStream(graphPath, LinkOption.NOFOLLOW_LINKS).use { input ->
                String(input.readAllBytes(), StandardCharsets.UTF_8)
            }
        } catch (_: IOException) {
            renderEmptyOrError("Unable to read codegraph.json safely within workspace bounds.")
            return
        }

        val safeGraphJson = escapeJsonForHtmlScript(rawGraphJson)
        val nonce = makeNonce()
        val csp = "default-src 'none'; style-src 'nonce-$nonce'; script-src 'nonce-$nonce';"

        // Workspace codegraph.json is untrusted input: embed it as escaped
        // application/json data and parse with JSON.parse under a strict nonce CSP.
        val html = """
            <!DOCTYPE html>
            <html>
            <head>
                <meta charset="utf-8">
                <meta http-equiv="Content-Security-Policy" content="$csp">
                <title>Selfware Code Map</title>
                <style nonce="$nonce">
                    #graph { font-size: 12px; overflow: auto; max-height: 90vh; }
                </style>
            </head>
            <body>
                <h3>Selfware Code Map</h3>
                <pre id="graph"></pre>
                <script id="codegraph-data" type="application/json" nonce="$nonce">$safeGraphJson</script>
                <script nonce="$nonce">
                    (function() {
                        const el = document.getElementById('graph');
                        const dataEl = document.getElementById('codegraph-data');
                        try {
                            const graph = JSON.parse((dataEl && dataEl.textContent) || '{}');
                            el.textContent = JSON.stringify(graph, null, 2);
                        } catch (err) {
                            el.textContent = 'Invalid codegraph.json: ' + (err && err.message ? err.message : String(err));
                        }
                    })();
                </script>
            </body>
            </html>
        """.trimIndent()

        browser.loadHTML(html)
    }

    companion object {
        internal const val MAX_CODEGRAPH_BYTES: Long = 32L * 1024L * 1024L
        internal const val MAX_EDITOR_CONTEXT_BYTES: Long = 4L * 1024L * 1024L
        private const val MAX_BINARY_SYMLINK_HOPS: Int = 40
        private const val NONCE_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
        private val SECURE_RANDOM = SecureRandom()

        /**
         * Returns `true` when the filesystem supports `"unix:nlink"` and `path` has more than
         * one hard link (`nlink > 1`), preventing in-place mutation or reading of hardlinked
         * external files planted inside an untrusted workspace (`P2 #8a`).
         */
        internal fun hasMultipleHardLinks(path: Path): Boolean {
            return try {
                val nlink = Files.getAttribute(path, "unix:nlink", LinkOption.NOFOLLOW_LINKS)
                (nlink as? Number)?.toLong()?.let { it > 1L } == true
            } catch (_: UnsupportedOperationException) {
                false
            } catch (_: IllegalArgumentException) {
                false
            }
        }

        /**
         * Resolve the real workspace root path while rejecting a symlinked workspace root leaf.
         * Allows OS root firmlinks/symlinks above the workspace directory (such as macOS `/var -> /private/var`).
         */
        internal fun resolveWorkspaceBaseRealPath(basePathStr: String): Path? {
            return try {
                val rawBase = Paths.get(basePathStr).toAbsolutePath().normalize()
                if (Files.isSymbolicLink(rawBase) || !Files.isDirectory(rawBase, LinkOption.NOFOLLOW_LINKS)) {
                    null
                } else {
                    rawBase.toRealPath()
                }
            } catch (_: IOException) {
                null
            } catch (_: InvalidPathException) {
                null
            }
        }

        /**
         * Containment verifier using segment-aware [Path.startsWith] (never raw string prefix matching,
         * which would confuse `/path/to/repo-evil` with `/path/to/repo`) and rejecting any symbolic
         * link component anywhere below the workspace root (`Files.isSymbolicLink` + [LinkOption.NOFOLLOW_LINKS]).
         */
        internal fun resolveContainedWorkspacePath(
            basePathStr: String,
            candidatePathStr: String,
            allowNonExistentLeaf: Boolean = false,
        ): Path? {
            return try {
                val rawBase = Paths.get(basePathStr).toAbsolutePath().normalize()
                val baseReal = resolveWorkspaceBaseRealPath(basePathStr) ?: return null
                val rawCandidate = Paths.get(candidatePathStr).toAbsolutePath().normalize()

                val relFromBase: Path = when {
                    rawCandidate.startsWith(baseReal) -> baseReal.relativize(rawCandidate)
                    rawCandidate.startsWith(rawBase) -> rawBase.relativize(rawCandidate)
                    else -> return null
                }

                if (relFromBase.toString().isEmpty()) {
                    return null
                }

                var cur = baseReal
                val segmentCount = relFromBase.nameCount
                for (idx in 0 until segmentCount) {
                    val seg = relFromBase.getName(idx)
                    val segName = seg.toString()
                    if (segName.isEmpty() || segName == "." || segName == "..") {
                        return null
                    }
                    cur = cur.resolve(seg)
                    if (Files.isSymbolicLink(cur)) {
                        return null
                    }
                    val isLeaf = (idx == segmentCount - 1)
                    if (!Files.exists(cur, LinkOption.NOFOLLOW_LINKS)) {
                        return if (isLeaf && allowNonExistentLeaf) {
                            val normalized = cur.normalize()
                            if (normalized.startsWith(baseReal) && normalized != baseReal) normalized else null
                        } else {
                            null
                        }
                    }
                    if (!isLeaf && !Files.isDirectory(cur, LinkOption.NOFOLLOW_LINKS)) {
                        return null
                    }
                }

                val candidateReal = cur.toRealPath(LinkOption.NOFOLLOW_LINKS)
                if (!candidateReal.startsWith(baseReal) || candidateReal == baseReal) {
                    return null
                }
                candidateReal
            } catch (_: IOException) {
                null
            } catch (_: InvalidPathException) {
                null
            }
        }

        private fun hostFsIsCaseInsensitive(): Boolean {
            val osName = System.getProperty("os.name", "").lowercase()
            return osName.contains("mac") || osName.contains("darwin") || osName.contains("win")
        }

        private fun isPathInsideOrEqual(
            candidate: Path,
            root: Path,
            caseInsensitive: Boolean = hostFsIsCaseInsensitive(),
        ): Boolean {
            val normCandidate = candidate.toAbsolutePath().normalize()
            val normRoot = root.toAbsolutePath().normalize()
            if (normCandidate.startsWith(normRoot)) {
                return true
            }
            if (!caseInsensitive) {
                return false
            }
            val candRootStr = normCandidate.root?.toString() ?: return false
            val baseRootStr = normRoot.root?.toString() ?: return false
            if (!candRootStr.equals(baseRootStr, ignoreCase = true)) {
                return false
            }
            if (normCandidate.nameCount < normRoot.nameCount) {
                return false
            }
            for (idx in 0 until normRoot.nameCount) {
                if (!normCandidate.getName(idx).toString().equals(normRoot.getName(idx).toString(), ignoreCase = true)) {
                    return false
                }
            }
            return true
        }

        /**
         * Validate and resolve an external `selfware` binary path strictly outside the opened
         * project root. Rejects bare names, relative paths, `.` or `..` traversal segments,
         * broken symlinks, directories, and any binary path (or intermediate symlink target via
         * [Files.readSymbolicLink] / [Path.toRealPath]) that resolves inside or equal to the
         * opened workspace root.
         */
        internal fun resolveTrustedExternalBinaryPath(
            basePathStr: String,
            candidateBinaryPathStr: String,
        ): Path? {
            return try {
                if (
                    basePathStr.isBlank() ||
                    basePathStr != basePathStr.trim() ||
                    basePathStr.indexOf('\u0000') >= 0 ||
                    candidateBinaryPathStr.isBlank() ||
                    candidateBinaryPathStr != candidateBinaryPathStr.trim() ||
                    candidateBinaryPathStr.indexOf('\u0000') >= 0 ||
                    candidateBinaryPathStr == "selfware" ||
                    candidateBinaryPathStr.equals("selfware.exe", ignoreCase = true)
                ) {
                    return null
                }

                val rawBaseInput = Paths.get(basePathStr)
                if (!rawBaseInput.isAbsolute) {
                    return null
                }
                val rawBase = rawBaseInput.normalize()
                val baseReal = rawBase.toRealPath()
                if (!Files.isDirectory(baseReal)) {
                    return null
                }
                val forbiddenRoots = listOf(rawBase, baseReal)

                val rawCandidateInput = Paths.get(candidateBinaryPathStr)
                if (!rawCandidateInput.isAbsolute || rawCandidateInput.nameCount < 1) {
                    return null
                }
                for (idx in 0 until rawCandidateInput.nameCount) {
                    val seg = rawCandidateInput.getName(idx).toString()
                    if (seg.isEmpty() || seg == "." || seg == "..") {
                        return null
                    }
                }

                val rawCandidate = rawCandidateInput.normalize()
                if (forbiddenRoots.any { root -> isPathInsideOrEqual(rawCandidate, root) }) {
                    return null
                }

                var current = rawCandidate
                var finishedHops = false
                for (hop in 0 until MAX_BINARY_SYMLINK_HOPS) {
                    if (forbiddenRoots.any { root -> isPathInsideOrEqual(current, root) }) {
                        return null
                    }
                    val rootPrefix = current.root ?: return null
                    if (current.nameCount < 1) {
                        return null
                    }

                    var prefix = rootPrefix
                    var nextHop: Path? = null
                    for (idx in 0 until current.nameCount) {
                        prefix = prefix.resolve(current.getName(idx))
                        if (!Files.exists(prefix, LinkOption.NOFOLLOW_LINKS) && !Files.isSymbolicLink(prefix)) {
                            return null
                        }
                        if (Files.isSymbolicLink(prefix)) {
                            val linkTarget = Files.readSymbolicLink(prefix)
                            var rebuilt = if (linkTarget.isAbsolute) {
                                linkTarget
                            } else {
                                (prefix.parent ?: return null).resolve(linkTarget)
                            }
                            for (remIdx in (idx + 1) until current.nameCount) {
                                rebuilt = rebuilt.resolve(current.getName(remIdx))
                            }
                            nextHop = rebuilt.toAbsolutePath().normalize()
                            break
                        }
                    }

                    if (nextHop != null) {
                        current = nextHop
                    } else {
                        finishedHops = true
                        break
                    }
                }

                if (!finishedHops) {
                    return null
                }

                val candidateReal = rawCandidate.toRealPath()
                if (!Files.isRegularFile(candidateReal, LinkOption.NOFOLLOW_LINKS)) {
                    return null
                }
                if (forbiddenRoots.any { root -> isPathInsideOrEqual(candidateReal, root) }) {
                    return null
                }
                candidateReal
            } catch (_: IOException) {
                null
            } catch (_: InvalidPathException) {
                null
            }
        }

        internal fun makeNonce(byteLength: Int = 32): String {
            val bytes = ByteArray(byteLength)
            SECURE_RANDOM.nextBytes(bytes)
            val sb = StringBuilder(byteLength)
            for (b in bytes) {
                sb.append(NONCE_ALPHABET[(b.toInt() and 0xff) % NONCE_ALPHABET.length])
            }
            return sb.toString()
        }

        /**
         * Escape `<`, `>`, `&`, U+2028, and U+2029 as `\uXXXX` so untrusted JSON
         * cannot terminate `<script>` or trigger HTML comment state (matches
         * `vscode-selfware/src/htmlSafe.ts` `serializeForHtmlScript`).
         */
        internal fun escapeJsonForHtmlScript(rawJson: String): String {
            val sb = StringBuilder(rawJson.length + 16)
            for (ch in rawJson) {
                when (ch) {
                    '<' -> sb.append("\\u003c")
                    '>' -> sb.append("\\u003e")
                    '&' -> sb.append("\\u0026")
                    '\u2028' -> sb.append("\\u2028")
                    '\u2029' -> sb.append("\\u2029")
                    else -> sb.append(ch)
                }
            }
            return sb.toString()
        }
    }
}

/**
 * Action opening and focusing the Selfware Code Map tool window (`selfware.openCodeMap`).
 */
class OpenCodeMapAction : AnAction(), DumbAware {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        ToolWindowManager.getInstance(project).getToolWindow("Selfware")?.activate(null)
    }
}

/**
 * Action adding the active file path to the Selfware Code Map context (`selfware.contextAdd`).
 */
class ContextAddAction : AnAction(), DumbAware {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        val basePath = project.basePath ?: return
        val vfile = e.getData(CommonDataKeys.VIRTUAL_FILE) ?: return

        val baseReal = CodeMapPanel.resolveWorkspaceBaseRealPath(basePath) ?: return
        val targetReal = CodeMapPanel.resolveContainedWorkspacePath(basePath, vfile.path) ?: return
        if (!Files.isRegularFile(targetReal, LinkOption.NOFOLLOW_LINKS)) {
            return
        }

        val relPath = baseReal.relativize(targetReal).toString().replace('\\', '/').trimStart('/')
        if (relPath.isEmpty()) {
            return
        }

        try {
            val ctxDirCandidate = baseReal.resolve(".selfware")
            if (Files.isSymbolicLink(ctxDirCandidate)) {
                return
            }
            if (Files.exists(ctxDirCandidate, LinkOption.NOFOLLOW_LINKS)) {
                if (!Files.isDirectory(ctxDirCandidate, LinkOption.NOFOLLOW_LINKS)) {
                    return
                }
            } else {
                Files.createDirectory(ctxDirCandidate)
            }
            val ctxDirReal = CodeMapPanel.resolveContainedWorkspacePath(basePath, ctxDirCandidate.toString()) ?: return

            val ctxFile = CodeMapPanel.resolveContainedWorkspacePath(
                basePath,
                ctxDirReal.resolve("editor-context.txt").toString(),
                allowNonExistentLeaf = true,
            ) ?: return
            if (Files.isSymbolicLink(ctxFile)) {
                return
            }

            val existing = linkedSetOf<String>()
            if (Files.exists(ctxFile, LinkOption.NOFOLLOW_LINKS)) {
                if (
                    !Files.isRegularFile(ctxFile, LinkOption.NOFOLLOW_LINKS) ||
                    CodeMapPanel.hasMultipleHardLinks(ctxFile) ||
                    Files.size(ctxFile) > CodeMapPanel.MAX_EDITOR_CONTEXT_BYTES
                ) {
                    return
                }
                Files.newInputStream(ctxFile, LinkOption.NOFOLLOW_LINKS).use { input ->
                    String(input.readAllBytes(), StandardCharsets.UTF_8)
                        .lineSequence()
                        .map { it.trim() }
                        .filter { it.isNotEmpty() }
                        .forEach { existing.add(it) }
                }
            }

            if (existing.add(relPath)) {
                val updatedBytes = existing.joinToString("\n", postfix = "\n").toByteArray(StandardCharsets.UTF_8)
                if (
                    Files.isSymbolicLink(ctxDirReal) ||
                    !Files.isDirectory(ctxDirReal, LinkOption.NOFOLLOW_LINKS)
                ) {
                    return
                }
                val tmpFile = Files.createTempFile(ctxDirReal, ".editor-context-", ".tmp")
                try {
                    if (
                        Files.isSymbolicLink(tmpFile) ||
                        !Files.isRegularFile(tmpFile, LinkOption.NOFOLLOW_LINKS) ||
                        CodeMapPanel.hasMultipleHardLinks(tmpFile)
                    ) {
                        return
                    }
                    Files.newOutputStream(
                        tmpFile,
                        StandardOpenOption.WRITE,
                        StandardOpenOption.TRUNCATE_EXISTING,
                        LinkOption.NOFOLLOW_LINKS,
                    ).use { out ->
                        out.write(updatedBytes)
                        out.flush()
                    }
                    if (Files.exists(ctxFile, LinkOption.NOFOLLOW_LINKS)) {
                        if (
                            Files.isSymbolicLink(ctxFile) ||
                            !Files.isRegularFile(ctxFile, LinkOption.NOFOLLOW_LINKS) ||
                            CodeMapPanel.hasMultipleHardLinks(ctxFile)
                        ) {
                            return
                        }
                    }
                    try {
                        Files.move(
                            tmpFile,
                            ctxFile,
                            StandardCopyOption.REPLACE_EXISTING,
                            StandardCopyOption.ATOMIC_MOVE,
                        )
                    } catch (_: AtomicMoveNotSupportedException) {
                        Files.move(tmpFile, ctxFile, StandardCopyOption.REPLACE_EXISTING)
                    }
                } finally {
                    try {
                        Files.deleteIfExists(tmpFile)
                    } catch (_: IOException) {
                        // Best-effort cleanup if move failed before unlinking tmpFile.
                    }
                }
            }
        } catch (_: IOException) {
            return
        }

        ToolWindowManager.getInstance(project).getToolWindow("Selfware")?.activate(null)
    }
}
