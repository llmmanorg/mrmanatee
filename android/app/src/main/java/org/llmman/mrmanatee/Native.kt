package org.llmman.mrmanatee

import android.content.Context

/** The Rust library: the same server and logic as the desktop program. */
object Native {
    init {
        System.loadLibrary("mrmanatee_mobile")
    }

    /** Returns "OK <port> <key>" or "ERR <reason>". */
    external fun start(filesDir: String, context: Context, host: Host): String

    external fun stop()
}
