package org.llmman.mrmanatee

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.TextView

/**
 * A web view over the server that runs inside this app. The page is the same
 * web front end the desktop program serves; everything it does is in Rust.
 * Music plays in the provider's official embedded player inside that page.
 * The page is loaded from the local server, so the embedded player sees the
 * page's own address as the embedding page (the Referer), and the page also
 * passes this app's identifier, org.llmman.mrmanatee, as widget_referrer.
 */
class MainActivity : Activity() {
    private lateinit var web: WebView
    private val host = Host(this)

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        web = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#0B2A3D"))
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            // The embedded player starts without a tap, as a smart speaker would.
            settings.mediaPlaybackRequiresUserGesture = false
            webViewClient = object : WebViewClient() {
                // Anything that is not the in-app page opens in the system browser.
                // Frames inside the page (the provider's embedded player) are
                // not navigations away from it.
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    if (!request.isForMainFrame || request.url.host == "127.0.0.1") return false
                    startActivity(Intent(Intent.ACTION_VIEW, request.url))
                    return true
                }
            }
        }
        setContentView(web)
        Thread {
            val reply = Native.start(filesDir.absolutePath, applicationContext, host)
            runOnUiThread {
                val parts = reply.split(" ", limit = 3)
                if (parts[0] == "OK") {
                    // The key travels in the fragment, which no request carries.
                    web.loadUrl("http://127.0.0.1:${parts[1]}/#key=${parts[2]}")
                } else {
                    setContentView(TextView(this).apply {
                        text = reply.removePrefix("ERR ")
                        setPadding(48, 96, 48, 48)
                    })
                }
            }
        }.start()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == MIC_REQUEST) {
            host.onPermissionResult(grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED)
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (web.canGoBack()) web.goBack() else super.onBackPressed()
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isFinishing) Native.stop()
    }

    companion object {
        const val MIC_REQUEST = 1
    }
}
