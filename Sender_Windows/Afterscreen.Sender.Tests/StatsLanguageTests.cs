using Afterscreen.Sender.Session;
using Xunit;

namespace Afterscreen.Sender.Tests;

public class StatsLanguageTests
{
    [Theory]
    [InlineData(true, "korean")]
    [InlineData(false, "english")]
    public void TheLanguageIsOneTheReceiverKnows(bool korean, string expected) =>
        Assert.Equal(expected, SenderSession.StatsLanguage(korean));
}
