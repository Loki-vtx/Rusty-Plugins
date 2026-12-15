phoenix.ui.addProfileTab({
  title: "Bio",
  render: async (ctx) => {
    if (!ctx.userId) {
      return [{ type: "text", text: "No user ID available for this profile." }];
    }

    try {
      const res = await phoenix.discord.get(`/users/${ctx.userId}/profile`);
      if (!res.ok) {
        return [{ type: "text", text: "Could not load this user's bio." }];
      }

      const data = res.json<{
        user_profile?: { bio?: string };
        user?: { bio?: string };
      }>();

      const bio = (data?.user_profile?.bio || data?.user?.bio || "").trim();
      if (!bio) {
        return [{ type: "text", text: "This user has no bio." }];
      }

      return [
        { type: "text", title: "Bio", text: bio },
        {
          type: "button",
          label: "Copy Bio",
          onPress: () => {
            phoenix.ui.copy(bio);
            phoenix.ui.toast("Bio copied!");
          },
        },
      ];
    } catch {
      return [{ type: "text", text: "Failed to read profile bio." }];
    }
  },
});