## Code quality

1. No spaghetti code, no hacky code, no workarounds. If a proper fix requires touching more code, do the proper fix.
2. Write clean code: easy to read, easy to understand, easy to change.

## Control flow

3. Every `if`, `else`, `for`, `while`, etc. must use braces `{ }`, even when the body is a single line.
4. Never put an `if`, `else`, `for`, or `while` and its body on the same line. The body goes on its own lines between the braces, one statement per line. `if (x) { a(); }` is not allowed, and neither is a one-line function body that holds one.

## Comments

5. Don't put comments inside method bodies unless they explain something that isn't obvious from the code.
6. Keep comments on definitions: doc comments on types and members (`///` in Rust, XML docs in C#), and comments on fields.
7. Don't add comments that only repeat what the code says.
8. Leave existing comments exactly as they were, including whitespace.

## Project layout and scope

9. New projects and modules follow the structure of their closest existing sibling (folders, naming, how dependency injection is registered).
10. Don't change code that isn't needed for the task. Adapt the new code to the existing behavior instead.
