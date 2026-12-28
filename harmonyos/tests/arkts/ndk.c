// Stands in for ArkUI's native API: prints what the template's app does with it.
#include <stdbool.h>
// what these headers leave out for C
typedef struct OH_PixelmapNative OH_PixelmapNative;
#include <arkui/native_interface.h>
#include <arkui/native_node.h>
#include <stdio.h>
#include <string.h>

typedef struct { int id; int type; } Node;
static Node nodes[8];
static int count, clicked;
static void (*receiver)(ArkUI_NodeEvent *);

static ArkUI_NodeHandle create(ArkUI_NodeType type) {
  nodes[count] = (Node){count, type};
  printf("create %d type %d\n", count, type);
  return (ArkUI_NodeHandle)&nodes[count++];
}
static int32_t add(ArkUI_NodeHandle parent, ArkUI_NodeHandle child) {
  printf("add %d to %d\n", ((Node *)child)->id, ((Node *)parent)->id);
  return 0;
}
static int32_t set(ArkUI_NodeHandle node, ArkUI_NodeAttributeType name, const ArkUI_AttributeItem *item) {
  printf("set %d %d", ((Node *)node)->id, name);
  for (int i = 0; i < item->size; i++) printf(" %g", item->value[i].f32);
  printf(item->string ? " '%s'\n" : "\n", item->string);
  return 0;
}
static int32_t on(ArkUI_NodeHandle node, ArkUI_NodeEventType type, int32_t target, void *data) {
  clicked = target;
  return 0;
}
static void receive(void (*f)(ArkUI_NodeEvent *)) { receiver = f; }
static ArkUI_NativeNodeAPI_1 api = {.version = 1, .createNode = create, .addChild = add, .setAttribute = set,
                                    .registerNodeEvent = on, .registerNodeEventReceiver = receive};

void *OH_ArkUI_QueryModuleInterfaceByName(ArkUI_NativeAPIVariantKind kind, const char *name) {
  return kind == ARKUI_NATIVE_NODE && !strcmp(name, "ArkUI_NativeNodeAPI_1") ? &api : NULL;
}
int32_t OH_ArkUI_GetNodeContentFromNapiValue(void *env, void *value, ArkUI_NodeContentHandle *content) {
  *content = env && value ? (ArkUI_NodeContentHandle)&nodes[7] : NULL;
  return *content ? 0 : 401;
}
int32_t OH_ArkUI_NodeEvent_GetTargetId(ArkUI_NodeEvent *event) { return *(int *)event; }
int32_t OH_ArkUI_NodeContent_AddNode(ArkUI_NodeContentHandle content, ArkUI_NodeHandle node) {
  printf("mount %d\n", ((Node *)node)->id);
  receiver((ArkUI_NodeEvent *)&clicked);
  fflush(stdout);
  return 0;
}
