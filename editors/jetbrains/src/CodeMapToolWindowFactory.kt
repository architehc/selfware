package com.selfware

import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.ToolWindow
import com.intellij.openapi.wm.ToolWindowFactory
import com.intellij.ui.content.ContentFactory
import com.intellij.ui.jcef.JBCefBrowser
import java.io.File
import java.security.SecureRandom

/**
 * Selfware Code Map -- JetBrains tool window scaffold.
 *
 * Creates an embedded JCEF (Chromium) panel that renders the code graph
 * using the same HTML/Canvas visualisation shared across editors.
 * Communication between Kotlin and the webview happens via a JS bridge.
 */
class CodeMapToolWindowFactory : ToolWindowFactory {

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

    private fun loadGraph() {
        val basePath = project.basePath ?: return
        val graphFile = File(basePath, "codegraph.json")

        if (!graphFile.exists()) {
            browser.loadHTML(
                """
                <!DOCTYPE html>
                <html>
                <head>
                    <meta charset="utf-8">
                    <meta http-equiv="Content-Security-Policy" content="default-src 'none';">
                </head>
                <body><p>codegraph.json not found. Run <code>cargo run --bin codegraph</code> first.</p></body>
                </html>
                """.trimIndent()
            )
            return
        }

        val rawGraphJson = graphFile.readText()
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
        private const val NONCE_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
        private val SECURE_RANDOM = SecureRandom()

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
