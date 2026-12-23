package net.projectflora.nativeoidc

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidRedirectSelectorTest {
    @Test
    fun verifiedAppLinkIsPreferred() {
        val selected =
            AndroidRedirectSelector.select(
                redirects =
                    AndroidRedirectConfiguration(
                        appLinkUri = "https://login.example.com/oauth/callback",
                        customSchemeUri = "com.example.app:/oauth/callback",
                    ),
                isVerifiedAppLink = { true },
                resolvesToCallbackActivity = { true },
            )

        assertEquals("https://login.example.com/oauth/callback", selected)
    }

    @Test
    fun customSchemeIsUsedWhenAppLinkIsNotVerified() {
        val selected =
            AndroidRedirectSelector.select(
                redirects =
                    AndroidRedirectConfiguration(
                        appLinkUri = "https://login.example.com/oauth/callback",
                        customSchemeUri = "com.example.app:/oauth/callback",
                    ),
                isVerifiedAppLink = { false },
                resolvesToCallbackActivity = { uri ->
                    uri.scheme == "com.example.app"
                },
            )

        assertEquals("com.example.app:/oauth/callback", selected)
    }

    @Test
    fun unverifiedAppLinkWithoutRegisteredFallbackFailsExplicitly() {
        assertThrows(AndroidAuthorizationAdapterException.InvalidRedirectConfiguration::class.java) {
            AndroidRedirectSelector.select(
                redirects =
                    AndroidRedirectConfiguration(
                        appLinkUri = "https://login.example.com/oauth/callback",
                        customSchemeUri = null,
                    ),
                isVerifiedAppLink = { false },
                resolvesToCallbackActivity = { false },
            )
        }
    }

    @Test
    fun customSchemeWithoutRegisteredCallbackActivityFails() {
        assertThrows(AndroidAuthorizationAdapterException.CallbackActivityNotRegistered::class.java) {
            AndroidRedirectSelector.select(
                redirects =
                    AndroidRedirectConfiguration(
                        appLinkUri = null,
                        customSchemeUri = "com.example.app:/oauth/callback",
                    ),
                isVerifiedAppLink = { true },
                resolvesToCallbackActivity = { false },
            )
        }
    }

    @Test
    fun redirectTargetIgnoresResponseQueryButRequiresExactRoute() {
        val expected =
            RedirectTarget.parse(
                "https://login.example.com:443/oauth/callback?registered=value",
            )
        val actual =
            RedirectTarget.parse(
                "https://LOGIN.example.com/oauth/callback?code=abc&state=xyz",
            )
        val wrongPath = RedirectTarget.parse("https://login.example.com/oauth/other")

        assertTrue(expected!!.matches(actual!!))
        assertFalse(expected.matches(wrongPath!!))
    }

    @Test
    fun callbackRegistryIgnoresOtherRoutesAndDeliversTheMatchingCallback() =
        runBlocking {
            val redirect =
                AndroidAuthorizationCallbackRegistry.register(
                    "com.example.app:/oauth/callback",
                )
            try {
                AndroidAuthorizationCallbackRegistry.deliver("com.example.app:/other?code=ignored")
                assertFalse(redirect.isCompleted)

                val callback = "com.example.app:/oauth/callback?code=auth-code&state=state"
                AndroidAuthorizationCallbackRegistry.deliver(callback)

                assertTrue(redirect.isCompleted)
                assertEquals(callback, redirect.await())
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun registryRejectsConcurrentRegistrationAndIgnoresDuplicateDelivery() =
        runBlocking {
            val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
            try {
                assertThrows(AndroidAuthorizationAdapterException.AuthorizationAlreadyRunning::class.java) {
                    AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
                }
                val first = "com.example.app:/callback?code=first&state=one"
                AndroidAuthorizationCallbackRegistry.deliver(first)
                AndroidAuthorizationCallbackRegistry.deliver("com.example.app:/callback?code=second&state=two")
                assertTrue("Expected the first callback to complete the redirect", redirect.isCompleted)
                assertEquals(first, redirect.await())
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun staleCleanupCannotUnregisterTheNextOperation() =
        runBlocking {
            val old = AndroidAuthorizationCallbackRegistry.register("com.example.app:/old")
            AndroidAuthorizationCallbackRegistry.deliver("com.example.app:/old?code=old")
            val current = AndroidAuthorizationCallbackRegistry.register("com.example.app:/current")
            try {
                AndroidAuthorizationCallbackRegistry.unregister(old)
                AndroidAuthorizationCallbackRegistry.deliver("com.example.app:/old?code=stale")
                assertFalse(current.isCompleted)
                val callback = "com.example.app:/current?code=current"
                AndroidAuthorizationCallbackRegistry.deliver(callback)
                assertTrue("Expected the current callback to complete the redirect", current.isCompleted)
                assertEquals(callback, current.await())
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(old)
                AndroidAuthorizationCallbackRegistry.unregister(current)
            }
        }

    @Test
    fun cancellationAndUnregisterAllowTheNextRegistration() =
        runBlocking {
            val old = AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
            try {
                old.cancel()
                try {
                    old.await()
                    throw AssertionError("cancelled callback returned a value")
                } catch (_: uniffi.native_oidc.FfiException.Cancelled) {
                }
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(old)
            }
            val current = AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
            try {
                assertFalse(current.isCompleted)
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(current)
            }
        }

    @Test
    fun matchingMalformedCallbacksReachCoreValidation() =
        runBlocking {
            for (suffix in listOf("?code=%GG", "?code=%FF", "?code=value#fragment", "?code=value&state=old-operation")) {
                val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
                try {
                    val callback = "com.example.app:/callback$suffix"
                    AndroidAuthorizationCallbackRegistry.deliver(callback)
                    assertTrue(redirect.isCompleted)
                    assertEquals(callback, redirect.await())
                } finally {
                    AndroidAuthorizationCallbackRegistry.unregister(redirect)
                }
            }
        }

    @Test
    fun concurrentDeliveriesCompleteOnlyOnce() =
        runBlocking {
            val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
            try {
                val start = java.util.concurrent.CountDownLatch(1)
                val callbacks = listOf("com.example.app:/callback?code=one", "com.example.app:/callback?code=two")
                val workers =
                    callbacks.map { callback ->
                        Thread {
                            start.await()
                            AndroidAuthorizationCallbackRegistry.deliver(callback)
                        }.apply { start() }
                    }
                start.countDown()
                workers.forEach {
                    it.join(5_000)
                    assertFalse(it.isAlive)
                }
                assertTrue("Expected one delivery to complete the redirect", redirect.isCompleted)
                assertTrue(callbacks.contains(redirect.await()))
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun appLinkMustUseHttpsWithAHost() {
        for (appLink in listOf("http://login.example.com/oauth/callback", "https:/oauth/callback")) {
            assertInvalidRedirect(appLink = appLink, customScheme = null, messagePart = "must use HTTPS")
        }
    }

    @Test
    fun appLinkMustUsePort443() {
        assertInvalidRedirect(
            appLink = "https://login.example.com:8443/oauth/callback",
            customScheme = null,
            messagePart = "port 443",
        )

        val selected =
            AndroidRedirectSelector.select(
                redirects =
                    AndroidRedirectConfiguration(
                        appLinkUri = "https://login.example.com:443/oauth/callback",
                        customSchemeUri = null,
                    ),
                isVerifiedAppLink = { true },
                resolvesToCallbackActivity = { true },
            )
        assertEquals("https://login.example.com:443/oauth/callback", selected)
    }

    @Test
    fun fallbackMustUseAHierarchicalCustomScheme() {
        for (customScheme in listOf(
            "http://login.example.com/oauth/callback",
            "HTTPS://login.example.com/oauth/callback",
            "com.example.app:oauth-callback",
        )) {
            assertInvalidRedirect(
                appLink = null,
                customScheme = customScheme,
                messagePart = "hierarchical custom URI scheme",
            )
        }
    }

    @Test
    fun neitherRedirectConfiguredFails() {
        assertInvalidRedirect(appLink = null, customScheme = null, messagePart = "Configure an App Link")
    }

    @Test
    fun redirectsMustBeAbsoluteWithoutUserInfoOrFragment() {
        val invalid =
            listOf(
                "/oauth/callback",
                "https://user@login.example.com/oauth/callback",
                "https://login.example.com/oauth/callback#fragment",
            )
        for (appLink in invalid) {
            assertInvalidRedirect(appLink = appLink, customScheme = null, messagePart = "The App Link redirect URI must be absolute")
        }
        for (customScheme in listOf("oauth/callback", "com.example.app://user@host/callback", "com.example.app:/callback#fragment")) {
            assertInvalidRedirect(
                appLink = null,
                customScheme = customScheme,
                messagePart = "The custom-scheme redirect URI must be absolute",
            )
        }
    }

    @Test
    fun unparsableRedirectsFail() {
        assertInvalidRedirect(
            appLink = "https://login.example.com/oauth callback",
            customScheme = null,
            messagePart = "The App Link redirect URI is invalid",
        )
        assertInvalidRedirect(
            appLink = null,
            customScheme = "com.example.app:/oauth callback",
            messagePart = "The custom-scheme redirect URI is invalid",
        )
    }

    @Test
    fun invalidFallbackFailsEvenWhenTheAppLinkIsUsable() {
        // Both URIs are validated before either is selected, so a broken
        // fallback is reported instead of surfacing only on devices where
        // the App Link is unverified.
        assertInvalidRedirect(
            appLink = "https://login.example.com/oauth/callback",
            customScheme = "https://login.example.com/fallback",
            messagePart = "hierarchical custom URI scheme",
        )
    }

    @Test
    fun verifiedAppLinkWithoutCallbackActivityUsesTheFallback() {
        val selected =
            AndroidRedirectSelector.select(
                redirects =
                    AndroidRedirectConfiguration(
                        appLinkUri = "https://login.example.com/oauth/callback",
                        customSchemeUri = "com.example.app:/oauth/callback",
                    ),
                isVerifiedAppLink = { true },
                resolvesToCallbackActivity = { uri -> uri.scheme == "com.example.app" },
            )

        assertEquals("com.example.app:/oauth/callback", selected)
    }

    @Test
    fun normalizedHostIsLowercaseAscii() {
        assertEquals("login.example.com", AndroidRedirectSelector.normalizedHost("LOGIN.Example.COM"))
        assertEquals("xn--bcher-kva.example", AndroidRedirectSelector.normalizedHost("b\u00fccher.example"))
    }

    @Test
    fun redirectTargetMatchesSchemeAndHostCaseInsensitively() {
        val expected = RedirectTarget.parse("com.example.app://Callback.Host/oauth/callback")!!

        assertTrue(expected.matches(RedirectTarget.parse("COM.EXAMPLE.APP://callback.host/oauth/callback")!!))
        assertFalse(expected.matches(RedirectTarget.parse("com.example.app://callback.host/OAUTH/callback")!!))
    }

    @Test
    fun redirectTargetAppliesDefaultPorts() {
        val https = RedirectTarget.parse("https://login.example.com/oauth/callback")!!
        val http = RedirectTarget.parse("http://login.example.com/oauth/callback")!!
        val custom = RedirectTarget.parse("com.example.app:/oauth/callback")!!

        assertEquals(443, https.port)
        assertEquals(80, http.port)
        assertEquals(-1, custom.port)
        assertTrue(https.matches(RedirectTarget.parse("HTTPS://login.example.com:443/oauth/callback")!!))
        assertTrue(http.matches(RedirectTarget.parse("http://login.example.com:80/oauth/callback")!!))
        assertFalse(https.matches(RedirectTarget.parse("https://login.example.com:8443/oauth/callback")!!))
        assertFalse(https.matches(http))
    }

    @Test
    fun redirectTargetTreatsAnEmptyPathAsRoot() {
        val root = RedirectTarget.parse("https://login.example.com/")!!

        assertTrue(root.matches(RedirectTarget.parse("https://login.example.com")!!))
        assertTrue(RedirectTarget.parse("https://login.example.com")!!.matches(root))
        assertFalse(root.matches(RedirectTarget.parse("https://login.example.com/oauth")!!))
    }

    @Test
    fun redirectTargetRequiresTheSameHostPresence() {
        val withoutHost = RedirectTarget.parse("com.example.app:/oauth/callback")!!
        val withHost = RedirectTarget.parse("com.example.app://host/oauth/callback")!!

        assertFalse(withoutHost.matches(withHost))
        assertFalse(withHost.matches(withoutHost))
        assertTrue(withoutHost.matches(RedirectTarget.parse("com.example.app:/oauth/callback")!!))
    }

    @Test
    fun redirectTargetRejectsInvalidUris() {
        val invalid =
            listOf(
                "/oauth/callback",
                "https://user@login.example.com/oauth/callback",
                "https://login.example.com/oauth/callback#fragment",
                "https://login.example.com/oauth callback",
                // IDN rejects a DNS label longer than 63 characters.
                "https://${"a".repeat(64)}.example.com/oauth/callback",
            )
        for (value in invalid) {
            assertNull("Expected $value to be rejected", RedirectTarget.parse(value))
        }
    }

    @Test
    fun registryRejectsAnInvalidRedirectUri() {
        assertThrows(AndroidAuthorizationAdapterException.InvalidRedirectConfiguration::class.java) {
            AndroidAuthorizationCallbackRegistry.register("/oauth/callback")
        }
        // The rejected registration leaves no route behind.
        AndroidAuthorizationCallbackRegistry.unregister(
            AndroidAuthorizationCallbackRegistry.register("com.example.app:/oauth/callback"),
        )
    }

    @Test
    fun registryIgnoresNullUnparsableAndUnregisteredCallbacks() =
        runBlocking {
            // Nothing registered: a delivery is dropped without failing.
            AndroidAuthorizationCallbackRegistry.deliver("com.example.app:/callback?code=early")
            AndroidAuthorizationCallbackRegistry.deliver(null)

            val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback")
            try {
                AndroidAuthorizationCallbackRegistry.deliver(null)
                AndroidAuthorizationCallbackRegistry.deliver("com.example.app:/call back?code=unparsable")
                AndroidAuthorizationCallbackRegistry.deliver("relative/callback?code=relative")
                assertFalse(redirect.isCompleted)

                val callback = "com.example.app:/callback?code=auth-code"
                AndroidAuthorizationCallbackRegistry.deliver(callback)
                assertTrue("Expected the matching callback to complete the redirect", redirect.isCompleted)
                assertEquals(callback, redirect.await())
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun unregisterIgnoresNull() {
        AndroidAuthorizationCallbackRegistry.unregister(null)
        AndroidAuthorizationCallbackRegistry.unregister(
            AndroidAuthorizationCallbackRegistry.register("com.example.app:/callback"),
        )
    }

    private fun assertInvalidRedirect(
        appLink: String?,
        customScheme: String?,
        messagePart: String,
    ) {
        val error =
            assertThrows(AndroidAuthorizationAdapterException.InvalidRedirectConfiguration::class.java) {
                AndroidRedirectSelector.select(
                    redirects = AndroidRedirectConfiguration(appLink, customScheme),
                    isVerifiedAppLink = { true },
                    resolvesToCallbackActivity = { true },
                )
            }
        assertTrue(
            "Expected a message containing \"$messagePart\" for ($appLink, $customScheme), got \"${error.message}\"",
            error.message.orEmpty().contains(messagePart),
        )
    }
}
