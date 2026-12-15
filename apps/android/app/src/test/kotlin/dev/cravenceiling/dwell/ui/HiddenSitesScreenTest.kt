package dev.cravenceiling.dwell.ui

import android.app.Application
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import dev.cravenceiling.dwell.HiddenSitesState
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class HiddenSitesScreenTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun addsAndRemovesTheTypedDomain() {
        val state = mutableStateOf(HiddenSitesState())
        var added = ""
        var removed = ""
        compose.setContent {
            HiddenSitesScreen(state.value, HiddenSitesActions({}, { site, onSuccess ->
                added = site
                onSuccess()
                state.value = HiddenSitesState(domains = listOf("example.com"))
            }, {
                removed = it
                state.value = HiddenSitesState()
            }))
        }
        compose.onNode(hasSetTextAction() and hasText("Website domain")).performTextInput("https://www.Example.com/x")
        compose.onNodeWithText("Add").performClick()
        assertEquals("https://www.Example.com/x", added)
        compose.onNode(hasSetTextAction()).assert(SemanticsMatcher.expectValue(SemanticsProperties.EditableText, AnnotatedString("")))
        compose.onNode(hasText("example.com") and !hasSetTextAction()).assertExists()
        compose.onNodeWithText("Remove").performClick()
        assertEquals("example.com", removed)
        compose.onNodeWithText("Remove").assertDoesNotExist()
    }

    @Test
    fun keepsTheInputUntilTheAddSucceeds() {
        var complete: (() -> Unit)? = null
        compose.setContent {
            HiddenSitesScreen(HiddenSitesState(), HiddenSitesActions({}, { _, onSuccess -> complete = onSuccess }, {}))
        }
        compose.onNode(hasSetTextAction()).performTextInput("example.com")
        compose.onNodeWithText("Add").performClick()
        compose.onNode(hasSetTextAction()).assert(SemanticsMatcher.expectValue(SemanticsProperties.EditableText, AnnotatedString("example.com")))
        compose.runOnIdle { complete!!() }
        compose.onNode(hasSetTextAction()).assert(SemanticsMatcher.expectValue(SemanticsProperties.EditableText, AnnotatedString("")))
    }

    @Test
    fun displaysValidationErrorsAndDisablesChangesWhileWorking() {
        compose.setContent {
            HiddenSitesScreen(HiddenSitesState(domains = listOf("example.com"), busy = true, error = "Enter a website domain, such as example.com."), HiddenSitesActions({}, { _, _ -> }, {}))
        }
        compose.onNodeWithText("Enter a website domain, such as example.com.").assertExists()
        compose.onNodeWithText("Add").assertIsNotEnabled()
        compose.onNodeWithText("Remove").assertIsNotEnabled()
    }
}
