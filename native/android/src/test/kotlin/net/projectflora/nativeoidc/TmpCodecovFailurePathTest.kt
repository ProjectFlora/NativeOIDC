package net.projectflora.nativeoidc

import org.junit.Assert.assertEquals
import org.junit.Test

// TEMPORARY: failure-path verification for #426 (plan step 7).
// This test fails on purpose to confirm the Android job stays failed while
// the Codecov upload step still runs and reports. Reverted right after.
class TmpCodecovFailurePathTest {
    @Test
    fun deliberateFailure() {
        assertEquals(1, 2)
    }
}