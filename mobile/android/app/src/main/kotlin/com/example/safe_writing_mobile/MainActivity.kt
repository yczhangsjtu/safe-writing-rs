package com.example.safe_writing_mobile

import android.content.Context
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.util.Log
import android.os.Looper
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.security.KeyStore
import java.util.concurrent.Executor
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.PBEKeySpec
import javax.crypto.SecretKeyFactory

class MainActivity : FlutterFragmentActivity() {
    private val channelName = "safe_writing/native"
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var pendingAuthResult: MethodChannel.Result? = null

    companion object {
        private const val KEY_ALIAS = "safe_writing_tee_wrap_v1"
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, channelName)
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "pbkdf2Sha256" -> {
                        val pw = call.argument<String>("password") ?: ""
                        val salt = call.argument<String>("salt") ?: ""
                        val iters = call.argument<Int>("iterations") ?: 20000
                        val keyLen = call.argument<Int>("key_len") ?: 32
                        Thread {
                            try {
                                val spec = PBEKeySpec(pw.toCharArray(), salt.toByteArray(Charsets.UTF_8), iters, keyLen * 8)
                                val skf = SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256")
                                val bytes = skf.generateSecret(spec).encoded
                                spec.clearPassword()
                                Handler(Looper.getMainLooper()).post {
                                    result.success(mapOf("success" to true, "key_hex" to bytesToHex(bytes)))
                                }
                            } catch (e: Exception) {
                                Handler(Looper.getMainLooper()).post {
                                    result.success(mapOf("success" to false, "error" to "kdf_failed", "detail" to (e.message ?: "")))
                                }
                            }
                        }.start()
                    }
                    "bioWrapSecretKey" ->
                        bioWrapSecretKey(call.argument<String>("bytes_hex") ?: "", result)
                    "bioUnwrapSecretKey" ->
                        bioUnwrapSecretKey(
                            call.argument<String>("cipher_hex") ?: "",
                            call.argument<String>("iv_hex") ?: "",
                            result,
                        )
                    "acquireMulticastLock" -> {
                        acquireLocks()
                        result.success(true)
                    }
                    "releaseMulticastLock" -> {
                        releaseLocks()
                        result.success(true)
                    }
                    "getDeviceModel" -> result.success(Build.MODEL ?: "Android")
                    "canAuthenticate" -> {
                        val bm = BiometricManager.from(this)
                        val strong = bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
                        result.success(mapOf("strong" to strong))
                    }
                    else -> result.notImplemented()
                }
            }
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    private fun createBioKey(): SecretKey {
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val spec = KeyGenParameterSpec.Builder(
            KEY_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setUserAuthenticationRequired(true)
            .setUserAuthenticationValidityDurationSeconds(30)
            .setInvalidatedByBiometricEnrollment(true)
            .build()
        gen.init(spec)
        return gen.generateKey()
    }

    private fun getOrCreateBioKey(): SecretKey {
        val ks = keyStore()
        val existing = ks.getKey(KEY_ALIAS, null) as? SecretKey
        return existing ?: createBioKey()
    }

    private fun bioWrapSecretKey(bytesHex: String, result: MethodChannel.Result) {
        try {
            val plain = hexToBytes(bytesHex)
            runPlainBioPrompt(result, "指纹验证", "验证指纹以加密保存密码") {
                try {
                    val key = getOrCreateBioKey()
                    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                    cipher.init(Cipher.ENCRYPT_MODE, key)
                    val enc = cipher.doFinal(plain)
                    val iv = cipher.iv.let { if (it.size >= 12) it.copyOf(12) else it }
                    mapOf(
                        "success" to true,
                        "cipher_hex" to bytesToHex(enc),
                        "iv_hex" to bytesToHex(iv),
                    )
                } catch (e: Exception) {
                    Log.e("SW_TEE", "wrap crypto failed: ${e.javaClass.name}: ${e.message}")
                    mapOf("success" to false, "error" to "crypto_error", "detail" to "${e.javaClass.name}: ${e.message}")
                }
            }
        } catch (e: Exception) {
            result.success(mapOf("success" to false, "error" to "init_failed", "detail" to (e.message ?: "")))
        }
    }

    private fun bioUnwrapSecretKey(cipherHex: String, ivHex: String, result: MethodChannel.Result) {
        try {
            val ks = keyStore()
            if (ks.getKey(KEY_ALIAS, null) == null) {
                result.success(mapOf("success" to false, "error" to "key_invalidated", "detail" to "key_null"))
                return
            }
            runPlainBioPrompt(result, "指纹验证", "第 1 步 / 共 2 步：请按指纹") {
                try {
                    val key = ks.getKey(KEY_ALIAS, null) as SecretKey
                    val rawIv = hexToBytes(ivHex)
                    val iv12 = if (rawIv.size >= 12) rawIv.copyOf(12) else rawIv
                    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, iv12))
                    val dec = cipher.doFinal(hexToBytes(cipherHex))
                    mapOf("success" to true, "key_hex" to bytesToHex(dec))
                } catch (e: Exception) {
                    Log.e("SW_TEE", "unwrap crypto failed: ${e.javaClass.name}: ${e.message}")
                    mapOf("success" to false, "error" to "crypto_error", "detail" to "${e.javaClass.name}: ${e.message}")
                }
            }
        } catch (e: Exception) {
            result.success(mapOf("success" to false, "error" to "init_failed", "detail" to (e.message ?: "")))
        }
    }

    private fun runPlainBioPrompt(
        result: MethodChannel.Result,
        title: String,
        subtitle: String,
        onOk: () -> Map<String, Any?>,
    ) {
        if (pendingAuthResult != null) {
            result.success(mapOf("success" to false, "error" to "busy"))
            return
        }
        pendingAuthResult = result

        val executor = Executor { command -> Handler(Looper.getMainLooper()).post(command) }
        val promptInfo = BiometricPrompt.PromptInfo.Builder()
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            .setTitle(title)
            .setSubtitle(subtitle)
            .setNegativeButtonText("取消")
            .build()

        BiometricPrompt(
            this,
            executor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(authResult: BiometricPrompt.AuthenticationResult) {
                    val r = try {
                        onOk()
                    } catch (e: Exception) {
                        mapOf("success" to false, "error" to "callback_error", "detail" to (e.message ?: ""))
                    }
                    finishAuth(r)
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    val cancelled = errorCode == BiometricPrompt.ERROR_USER_CANCELED ||
                        errorCode == BiometricPrompt.ERROR_CANCELED ||
                        errorCode == BiometricPrompt.ERROR_NEGATIVE_BUTTON ||
                        errorCode == BiometricPrompt.ERROR_TIMEOUT
                    finishAuth(
                        mapOf(
                            "success" to false,
                            "error" to if (cancelled) "cancelled" else "bio_error_$errorCode",
                            "detail" to errString.toString(),
                        ),
                    )
                }

                override fun onAuthenticationFailed() {
                }
            },
        ).authenticate(promptInfo)
    }

    private fun finishAuth(value: Map<String, Any?>) {
        val r = pendingAuthResult
        pendingAuthResult = null
        r?.success(value)
    }

    private fun hexToBytes(s: String): ByteArray {
        val clean = s.trim()
        if (clean.length % 2 != 0) return ByteArray(0)
        return ByteArray(clean.length / 2) { i ->
            clean.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }
    }

    private fun bytesToHex(b: ByteArray): String = b.joinToString("") { "%02x".format(it.toInt() and 0xff) }

    private fun acquireLocks() {
        try {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            if (multicastLock == null) {
                multicastLock = wm.createMulticastLock("safe_writing_sync_mc").apply {
                    setReferenceCounted(false)
                }
            }
            if (multicastLock?.isHeld != true) multicastLock?.acquire()
            if (wifiLock == null) {
                @Suppress("DEPRECATION")
                wifiLock = wm.createWifiLock(WifiManager.WIFI_MODE_FULL, "safe_writing_sync_wifi").apply {
                    setReferenceCounted(false)
                }
            }
            if (wifiLock?.isHeld != true) wifiLock?.acquire()
        } catch (e: Exception) {
            android.util.Log.w("SW_WIFI", "acquire locks skipped: ${e.message}")
        }
    }

    private fun releaseLocks() {
        try {
            if (multicastLock?.isHeld == true) multicastLock?.release()
        } catch (_: Exception) {
        }
        try {
            if (wifiLock?.isHeld == true) wifiLock?.release()
        } catch (_: Exception) {
        }
    }

    override fun onDestroy() {
        releaseLocks()
        super.onDestroy()
    }
}
