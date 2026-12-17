phoenix.ui.addMessageAction({ 
    label: "Copy Author",
    onPress: (ctx) => {
    const id = ctx.message?.author?.id;
    if (id) {
    phoenix.ui.copy(id)
    phoenix.ui.toast("Copied mf's id")
    }
   }
 }
);