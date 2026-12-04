package wiki.veritas.animus

import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import org.junit.Test
import org.w3c.dom.Element

class I18nParityTest {

    private val placeholderRegex = Regex("%[0-9]+\\$[sd]")

    private fun locateResFile(relPath: String): File {
        val candidates = listOf(
            File("src/main/res/$relPath"),
            File("app/src/main/res/$relPath"),
            File("android/app/src/main/res/$relPath"),
        )
        return candidates.firstOrNull { it.isFile }
            ?: error("Could not locate $relPath from cwd=${File(".").absolutePath}")
    }

    private fun parseStringsXml(file: File): Map<String, String> {
        val doc = DocumentBuilderFactory.newInstance()
            .newDocumentBuilder()
            .parse(file)
        val nodes = doc.getElementsByTagName("string")
        val map = linkedMapOf<String, String>()
        for (i in 0 until nodes.length) {
            val el = nodes.item(i) as Element
            val name = el.getAttribute("name")
            assertTrue(name.isNotBlank(), "Empty string name in ${file.path}")
            assertTrue(name !in map, "Duplicate string key '$name' in ${file.path}")
            map[name] = el.textContent ?: ""
        }
        return map
    }

    @Test
    fun englishAndSimplifiedChineseStringsHaveExactKeyAndPlaceholderParity() {
        val enStrings = parseStringsXml(locateResFile("values/strings.xml"))
        val zhStrings = parseStringsXml(locateResFile("values-zh-rCN/strings.xml"))

        assertTrue(enStrings.size >= 80, "Expected comprehensive localized string set, got ${enStrings.size}")

        val missingInZh = enStrings.keys - zhStrings.keys
        val extraInZh = zhStrings.keys - enStrings.keys
        assertEquals(emptySet(), missingInZh, "Keys missing in values-zh-rCN/strings.xml: $missingInZh")
        assertEquals(emptySet(), extraInZh, "Extra keys in values-zh-rCN/strings.xml: $extraInZh")

        for ((key, enValue) in enStrings) {
            val zhValue = zhStrings.getValue(key)
            assertTrue(enValue.isNotBlank(), "English value for '$key' must not be blank")
            assertTrue(zhValue.isNotBlank(), "Chinese value for '$key' must not be blank")

            val enPlaceholders = placeholderRegex.findAll(enValue).map { it.value }.sorted().toList()
            val zhPlaceholders = placeholderRegex.findAll(zhValue).map { it.value }.sorted().toList()
            assertEquals(
                enPlaceholders,
                zhPlaceholders,
                "Format placeholder mismatch for key '$key': en=$enPlaceholders vs zh=$zhPlaceholders",
            )
        }
    }
}
