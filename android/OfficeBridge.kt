package com.aaykra.office

import android.util.Base64

/** Kotlin facade over the Rust `office_android` cdylib. */
object OfficeBridge {
    init {
        System.loadLibrary("office_android")
    }

    private external fun version(): ByteArray
    private external fun open(path: ByteArray): Long
    private external fun kind(handle: Long): Int
    private external fun title(handle: Long): ByteArray
    private external fun pageCount(handle: Long): Int
    private external fun pageText(handle: Long, index: Int): ByteArray
    private external fun exportPdf(handle: Long, outPath: ByteArray): Int
    private external fun saveAs(handle: Long, outPath: ByteArray, format: ByteArray): Int
    private external fun lastError(): ByteArray
    private external fun close(handle: Long)
    private external fun imagesToPdf(imagesJson: ByteArray): ByteArray?

    fun libraryVersion(): String = version().decodeToString()

    fun open(path: String): Long {
        val handle = open(path.toByteArray())
        check(handle > 0) { lastError().decodeToString() }
        return handle
    }

    fun title(handle: Long): String = title(handle).decodeToString()
    fun pageText(handle: Long, index: Int): String = pageText(handle, index).decodeToString()

    fun exportPdf(handle: Long, outPath: String) {
        val code = exportPdf(handle, outPath.toByteArray())
        check(code == 0) { lastError().decodeToString() }
    }

    fun saveAs(handle: Long, outPath: String, format: String) {
        val code = saveAs(handle, outPath.toByteArray(), format.toByteArray())
        check(code == 0) { lastError().decodeToString() }
    }

    fun imagesToPdf(images: List<ByteArray>): ByteArray {
        val json = images.joinToString(prefix = "[", postfix = "]") {
            "\"" + Base64.encodeToString(it, Base64.NO_WRAP) + "\""
        }
        return imagesToPdf(json.toByteArray())
            ?: error(lastError().decodeToString())
    }

    fun close(handle: Long) = close(handle)

    enum class Kind { WRITER, CALC, SLIDES, PDF }

    fun kind(handle: Long): Kind = when (kind(handle)) {
        0 -> Kind.WRITER
        1 -> Kind.CALC
        2 -> Kind.SLIDES
        3 -> Kind.PDF
        else -> error(lastError().decodeToString())
    }
}
