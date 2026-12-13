package io.genoryn.wallet

import org.junit.Assert.*
import org.junit.Test

class UpdatePolicyTest {
    @Test fun versionsHaveStrictMonotonicCodes() {
        assertEquals(1_000_072L, UpdatePolicy.versionCode("1.0.72"))
        assertTrue(UpdatePolicy.versionCode("1.1.0") > UpdatePolicy.versionCode("1.0.999"))
        for (value in listOf("v1.0.72", "1.0", "1.0.72-beta", "-1.0.72", "1.1000.0", "1.0.72/evil", "01.0.72")) {
            assertTrue("reject invalid version", runCatching { UpdatePolicy.versionCode(value) }.isFailure)
        }
    }
    @Test fun checksumIsBoundToExactlyOneVersionedAndroidFile() {
        val hash = "ab".repeat(32)
        val name = "genoryn-krypton-1.0.72-android.apk"
        assertEquals(hash, UpdatePolicy.checksum(hash + "  " + name + "\n", name))
        for (manifest in listOf(hash + "  other.apk\n", hash + "  ../" + name, hash + "  " + name + "\n" + hash + "  " + name, "not-a-hash  " + name)) {
            assertTrue(runCatching { UpdatePolicy.checksum(manifest, name) }.isFailure)
        }
        assertTrue(runCatching { UpdatePolicy.checksum(hash + "  " + name, "genoryn-krypton-android.apk") }.isFailure)
    }
}

