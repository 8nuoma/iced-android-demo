package rs.iced.a11y

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Rect
import android.os.Bundle
import android.view.View
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeProvider

/**
 * Exposes the iced semantic tree as virtual accessibility nodes.
 * Wire format matches the Rust serializer; the 0x1f/0x1e separators and field order are shared.
 */
class AccessibilityBridge private constructor() {
    companion object {
        private const val HOST_ID = View.NO_ID

        private const val FIELD_SEPARATOR = '\u001f'
        private const val RECORD_SEPARATOR = '\u001e'

        @Volatile
        private var host: View? = null

        @Volatile
        private var nodes: Array<Node> = emptyArray()

        @Volatile
        private var payload: String = ""

        // Window-relative "x,y", replayed through the app's own pointer pipeline.
        @Volatile
        private var pendingClick: String? = null

        // Window-relative "x,y,dy"; a scroll action becomes a wheel event at the node center.
        @Volatile
        private var pendingScroll: String? = null

        @Volatile
        private var pendingText: String? = null

        /** Must run on the UI thread; a second install replaces the previous host. */
        @JvmStatic
        fun install(activity: Activity) {
            val decor = activity.window.decorView
            decor.accessibilityDelegate = Delegate()
            decor.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
            host = decor
        }

        /**
         * Native thread, every redraw; dropped before parsing when accessibility is disabled.
         */
        @JvmStatic
        fun setNodes(next: String?) {
            if (next == null) {
                return
            }

            val current = host ?: return
            if (next == payload) {
                return
            }

            val manager = current.context.getSystemService(Context.ACCESSIBILITY_SERVICE)
                as? AccessibilityManager
            if (manager == null || !manager.isEnabled) {
                return
            }

            payload = next
            val previous = nodes
            nodes = parse(next)

            val event = AccessibilityEvent.obtain(
                AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
            )
            event.packageName = current.context.packageName
            event.className = current.javaClass.name
            event.contentChangeTypes = AccessibilityEvent.CONTENT_CHANGE_TYPE_SUBTREE
            current.sendAccessibilityEventUnchecked(event)

            announceTextChanges(current, previous, nodes)
        }

        // Only text inputs are announced; static labels would drown the user in speech.
        private fun announceTextChanges(host: View, before: Array<Node>, after: Array<Node>) {
            val changed = after.filter { node ->
                node.role == "text_input" &&
                    before.firstOrNull { it.id == node.id }?.value?.let { it != node.value } == true
            }

            for (node in changed) {
                val event = AccessibilityEvent.obtain(
                    AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED
                )
                event.packageName = host.context.packageName
                event.className = host.javaClass.name
                event.text.add(node.value)
                event.setSource(host, node.id)
                host.sendAccessibilityEventUnchecked(event)
            }
        }

        @JvmStatic
        fun takeClick(): String? {
            val click = pendingClick
            pendingClick = null
            return click
        }

        @JvmStatic
        fun takeScroll(): String? {
            val scroll = pendingScroll
            pendingScroll = null
            return scroll
        }

        @JvmStatic
        fun takeText(): String? {
            val text = pendingText
            pendingText = null
            return text
        }

        /** Drops malformed records instead of throwing on the native thread. */
        private fun parse(text: String): Array<Node> {
            val parsed = ArrayList<Node>()
            var start = 0

            while (start < text.length) {
                var end = text.indexOf(RECORD_SEPARATOR, start)
                if (end < 0) {
                    end = text.length
                }
                if (end > start) {
                    val fields = text.substring(start, end)
                        .split(FIELD_SEPARATOR.toString())
                    if (fields.size == 11) {
                        try {
                            parsed.add(
                                Node(
                                    fields[0].toInt(),
                                    fields[1],
                                    fields[2],
                                    fields[3],
                                    fields[4].toFloat(),
                                    fields[5].toFloat(),
                                    fields[6].toFloat(),
                                    fields[7].toFloat(),
                                    fields[8].toInt(),
                                    fields[9].toInt() != 0,
                                    fields[10].toInt() != 0
                                )
                            )
                        } catch (ignored: NumberFormatException) {
                            // A malformed record is dropped; the next frame replaces the tree.
                        }
                    }
                }
                start = end + 1
            }

            return parsed.toTypedArray()
        }

        private fun classNameFor(role: String): String = when (role) {
            "button" -> "android.widget.Button"
            "text" -> "android.widget.TextView"
            "text_input" -> "android.widget.EditText"
            "checkbox" -> "android.widget.CheckBox"
            "scrollable" -> "android.widget.ScrollView"
            "image" -> "android.widget.ImageView"
            else -> "android.view.View"
        }
    }

    private class Node(
        val id: Int,
        val role: String,
        val label: String,
        val value: String,
        val left: Float,
        val top: Float,
        val right: Float,
        val bottom: Float,
        val checked: Int,
        val enabled: Boolean,
        val focused: Boolean
    ) {
        fun contains(other: Node): Boolean = left <= other.left &&
            top <= other.top &&
            right >= other.right &&
            bottom >= other.bottom &&
            (
                left < other.left || top < other.top ||
                    right > other.right || bottom > other.bottom
                )
    }

    private class Tree private constructor(
        private val parents: IntArray,
        private val children: Array<MutableList<Int>>
    ) {
        fun roots(): List<Int> = parents.indices.filter { parents[it] < 0 }

        fun childrenOf(index: Int): List<Int> = children[index]

        companion object {
            fun build(nodes: Array<Node>): Tree {
                val parents = IntArray(nodes.size) { -1 }

                for (index in nodes.indices) {
                    parents[index] = nodes.indices
                        .filter { candidate ->
                            candidate != index && nodes[candidate].contains(nodes[index])
                        }
                        .minByOrNull { candidate ->
                            val outer = nodes[candidate]
                            (outer.right - outer.left) * (outer.bottom - outer.top)
                        }
                        ?: -1
                }

                val children = Array(nodes.size) { mutableListOf<Int>() }
                for (index in nodes.indices) {
                    val parent = parents[index]
                    if (parent >= 0) {
                        children[parent].add(index)
                    }
                }

                return Tree(parents, children)
            }
        }
    }

    private class Delegate : View.AccessibilityDelegate() {
        override fun getAccessibilityNodeProvider(host: View): AccessibilityNodeProvider =
            Provider(host)
    }

    private class Provider(private val view: View) : AccessibilityNodeProvider() {
        override fun createAccessibilityNodeInfo(virtualViewId: Int): AccessibilityNodeInfo? {
            val snapshot = nodes
            val tree = Tree.build(snapshot)

            if (virtualViewId == HOST_ID) {
                val info = AccessibilityNodeInfo.obtain(view)
                view.onInitializeAccessibilityNodeInfo(info)
                info.packageName = view.context.packageName
                for (index in tree.roots()) {
                    val node = snapshot[index]

                    if (!screenBounds(node).isEmpty) {
                        info.addChild(view, node.id)
                    }
                }
                return info
            }

            val index = snapshot.indexOfFirst { it.id == virtualViewId }
            if (index < 0) {
                return null
            }

            val node = snapshot[index]
            val info = nodeInfo(node)

            for (childIndex in tree.childrenOf(index)) {
                val child = snapshot[childIndex]
                if (!screenBounds(child).isEmpty) {
                    info.addChild(view, child.id)
                }
            }

            return info
        }

        override fun performAction(virtualViewId: Int, action: Int, arguments: Bundle?): Boolean =
            when (action) {
                AccessibilityNodeInfo.ACTION_SCROLL_FORWARD,
                AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD ->
                    performScroll(virtualViewId, action)
                AccessibilityNodeInfo.ACTION_SET_TEXT ->
                    performSetText(virtualViewId, arguments)
                AccessibilityNodeInfo.ACTION_CLICK -> performClick(virtualViewId)
                AccessibilityNodeInfo.ACTION_COPY -> performCopy(virtualViewId)
                AccessibilityNodeInfo.ACTION_CUT -> performCut(virtualViewId)

                else -> false
            }

        // Forward is a negative delta: iced moves content down for a forward scroll.
        private fun performScroll(virtualViewId: Int, action: Int): Boolean {
            val node = nodes.firstOrNull { it.id == virtualViewId } ?: return false
            if (node.role != "scrollable") {
                return false
            }

            val bounds = screenBounds(node)
            val location = IntArray(2)
            view.getLocationOnScreen(location)

            val dy = if (action == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD) {
                -3.0
            } else {
                3.0
            }
            pendingScroll = "${bounds.centerX() - location[0]}," +
                "${bounds.centerY() - location[1]},$dy"
            return true
        }

        private fun performSetText(virtualViewId: Int, arguments: Bundle?): Boolean {
            val node = nodes.firstOrNull { it.id == virtualViewId } ?: return false
            if (node.role != "text_input") {
                return false
            }

            val text = arguments?.getCharSequence(
                AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE
            ) ?: return false

            pendingText = text.toString()
            return true
        }

        private fun performCopy(virtualViewId: Int): Boolean {
            val node = nodes.firstOrNull { it.id == virtualViewId } ?: return false
            if (node.role != "text_input" || node.value.isEmpty()) {
                return false
            }

            val clipboard = view.context.getSystemService(Context.CLIPBOARD_SERVICE)
                as? ClipboardManager ?: return false
            clipboard.setPrimaryClip(ClipData.newPlainText("iced", node.value))
            return true
        }

        private fun performCut(virtualViewId: Int): Boolean {
            if (!performCopy(virtualViewId)) {
                return false
            }

            pendingText = ""
            return true
        }

        private fun performClick(virtualViewId: Int): Boolean {
            for (node in nodes) {
                if (node.id != virtualViewId) {
                    continue
                }

                val bounds = screenBounds(node)
                val location = IntArray(2)
                view.getLocationOnScreen(location)

                pendingClick = "${bounds.centerX() - location[0]}," +
                    "${bounds.centerY() - location[1]}"
                return true
            }

            return false
        }

        private fun nodeInfo(node: Node): AccessibilityNodeInfo {
            val info = AccessibilityNodeInfo.obtain(view, node.id)
            info.packageName = view.context.packageName
            info.className = classNameFor(node.role)

            if (node.label.isNotEmpty()) {
                info.text = node.label
            } else if (node.value.isNotEmpty()) {
                info.text = node.value
            }

            if (node.label.isNotEmpty() && node.value.isNotEmpty()) {
                info.contentDescription = node.value
            }

            val bounds = screenBounds(node)
            info.setBoundsInScreen(bounds)
            info.isVisibleToUser = !bounds.isEmpty
            info.isEnabled = node.enabled
            info.isFocusable = true
            info.isScrollable = node.role == "scrollable"

            info.isFocused = node.focused

            // -1 means the role has no checked state; a service must not draw a toggle.
            if (node.checked >= 0) {
                info.isCheckable = true
                info.isChecked = node.checked == 1
            }

            if (node.role == "button" || node.role == "checkbox") {
                info.isClickable = true
                info.addAction(AccessibilityNodeInfo.ACTION_CLICK)
            }

            if (node.role == "scrollable") {
                info.addAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD)
                info.addAction(AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD)
            }

            if (node.role == "text_input" && node.value.isNotEmpty()) {
                info.addAction(AccessibilityNodeInfo.ACTION_COPY)
                info.addAction(AccessibilityNodeInfo.ACTION_CUT)
            }

            return info
        }

        private fun screenBounds(node: Node): Rect {
            val location = IntArray(2)
            view.getLocationOnScreen(location)
            val density = view.resources.displayMetrics.density
            return Rect(
                location[0] + Math.round(node.left * density),
                location[1] + Math.round(node.top * density),
                location[0] + Math.round(node.right * density),
                location[1] + Math.round(node.bottom * density)
            )
        }
    }
}
