#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef struct Node {
    struct Node *left;
    struct Node *right;
} Node;

static Node *make_tree(int64_t depth) {
    if (depth <= 0) return NULL;
    Node *node = (Node *)malloc(sizeof(Node));
    node->left = make_tree(depth - 1);
    node->right = make_tree(depth - 1);
    return node;
}

static int64_t check_tree(const Node *node) {
    if (!node) return 1;
    return 1 + check_tree(node->left) + check_tree(node->right);
}

static void free_tree(Node *node) {
    if (!node) return;
    free_tree(node->left);
    free_tree(node->right);
    free(node);
}

int main(void) {
    const int64_t least = 4;
    const int64_t most = 18;
    Node *top = make_tree(most + 1);
    int64_t total = check_tree(top);
    free_tree(top);

    Node *kept = make_tree(most);
    for (int64_t depth = least; depth <= most; depth += 2) {
        int64_t rounds = 1LL << (most - depth + least);
        for (int64_t r = 0; r < rounds; r++) {
            Node *t = make_tree(depth);
            total += check_tree(t);
            free_tree(t);
        }
    }
    total += check_tree(kept);
    free_tree(kept);
    printf("%lld\n", (long long)total);
    return 0;
}
