using System.ComponentModel;
using System.Text.Json;
using KP70Studio.Web;

namespace BT.Haptics.Web.Tests;

public sealed class ApiErrorHandlingTests
{
    [Theory]
    [InlineData(400, typeof(ArgumentException))]
    [InlineData(400, typeof(InvalidDataException))]
    [InlineData(400, typeof(JsonException))]
    [InlineData(404, typeof(KeyNotFoundException))]
    [InlineData(409, typeof(InvalidOperationException))]
    [InlineData(409, typeof(TimeoutException))]
    [InlineData(503, typeof(IOException))]
    [InlineData(503, typeof(UnauthorizedAccessException))]
    [InlineData(503, typeof(Win32Exception))]
    public void ExpectedErrorsHaveStableStatusCodes(int expected, Type errorType)
    {
        Exception error = (Exception)Activator.CreateInstance(errorType, "test")!;

        Assert.True(ApiErrorHandling.ShouldHandle(error));
        Assert.Equal(expected, ApiErrorHandling.StatusCode(error));
    }

    [Fact]
    public void UnexpectedErrorsAreNotConvertedToClientErrors()
    {
        var error = new NotSupportedException("unexpected");

        Assert.False(ApiErrorHandling.ShouldHandle(error));
    }

    [Fact]
    public void JsonErrorsDoNotExposeParserDetails()
    {
        var error = new JsonException("sensitive parser detail");

        Assert.Equal("无法读取 JSON 配置。", ApiErrorHandling.Message(error));
    }
}
